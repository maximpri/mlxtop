// SPDX-License-Identifier: MIT
//! Process detection, grouping and per-process page-in rates.
use crate::domain::{Consumer, LlmProcess, ProcessSnapshot};
use crate::history::delta;
use crate::host::{Host, Platform};
use std::collections::HashMap;
use std::time::{Duration, Instant};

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
    parse_processes_with_names(text, Platform::Linux).0
}

/// Parse `ps` output once into both the `ProcessSnapshot` and a full
/// `pid -> executable name` map for reuse by `compressed_memory`.
pub(crate) fn parse_processes_with_names(
    text: &str,
    platform: Platform,
) -> (ProcessSnapshot, std::collections::HashMap<u32, String>) {
    let rows: Vec<ProcessRow> = text
        .lines()
        .filter_map(|line| parse_ps_line(line, platform))
        .collect();
    let names = rows.iter().map(|row| (row.pid, row.name.clone())).collect();
    (snapshot(rows), names)
}

fn parse_ps_line(line: &str, platform: Platform) -> Option<ProcessRow> {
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
                if platform == Platform::MacOs { 6 } else { 7 },
            )
        } else {
            (None, "?".into(), None, 3, 4)
        };
    let name_field = fields.get(name_index)?;
    let command = fields
        .get(command_index..)
        .map(|parts| parts.join(" "))
        .unwrap_or_default();
    // Darwin's command starts with the executable, including spaces in
    // app bundles. Linux supplies a separate comm field. Also accept older
    // captures with a truncated path followed by the full command.
    let name = if name_index == command_index
        || (name_field.starts_with('/') && command.starts_with(name_field))
    {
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

/// Darwin pays for a separate argument lookup for every process in an
/// "args" listing. Poll the counters and process identity together, and
/// only look up commands for new identities between full refreshes.
#[derive(Default)]
pub(crate) struct MacProcessCache {
    identities: HashMap<u32, MacIdentity>,
    refreshed: Option<Instant>,
}

struct MacIdentity {
    tag: String,
    name: String,
    provider: Option<String>,
    hidden: bool,
    // Retain command lines only for runtimes, as in ProcessSnapshot.
    command: Option<String>,
}

impl MacIdentity {
    fn from_args(tag: String, args: &str) -> Self {
        let command = args.split_whitespace().collect::<Vec<_>>().join(" ");
        let name = executable_name(&command);
        let provider = process_provider(&name, &command);
        Self {
            tag,
            hidden: hidden_consumer(&name, &command),
            command: provider.is_some().then_some(command),
            name,
            provider,
        }
    }
}

impl MacProcessCache {
    const REFRESH: Duration = Duration::from_secs(10);
    // Bound the number of ps subprocesses on a busy host.
    const BULK_THRESHOLD: usize = 4;

    fn commands(host: &dyn Host) -> Option<HashMap<u32, String>> {
        let args = host.command("/bin/ps", &["-axo", "pid=,args="])?;
        let mut commands = HashMap::new();
        for line in args.lines().filter(|line| !line.trim().is_empty()) {
            let (pid, command) = line.trim_start().split_once(char::is_whitespace)?;
            commands.insert(pid.parse::<u32>().ok()?, command.trim_start().to_owned());
        }
        (!commands.is_empty()).then_some(commands)
    }

    pub(crate) fn read(
        &mut self,
        host: &dyn Host,
        now: Instant,
    ) -> Option<(ProcessSnapshot, HashMap<u32, String>)> {
        // Treat the start time and kernel name as one opaque field. The
        // kernel name can be truncated and is unsuitable for detection.
        let listing = host.command(
            "/bin/ps",
            &[
                "-axo",
                "pid=,rss=,%cpu=,%mem=,state=,pagein=,lstart=,ucomm=",
            ],
        )?;
        let mut rows = listing
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| parse_ps_line(line, Platform::MacOs))
            .collect::<Option<Vec<_>>>()?;
        // The listing always includes ps itself, which exits before the
        // second lookup. Don't pay for a guaranteed miss each poll.
        rows.retain(|row| !row.command.ends_with(" ps"));
        if rows.is_empty() {
            return None;
        }
        let misses = rows
            .iter()
            .filter(|row| {
                self.identities
                    .get(&row.pid)
                    .is_none_or(|id| id.tag != row.command)
            })
            .take(Self::BULK_THRESHOLD)
            .count();
        // Refresh even unchanged identities periodically. A launcher can
        // exec another program with the same short name and start time.
        let refresh = misses >= Self::BULK_THRESHOLD
            || self
                .refreshed
                .is_none_or(|at| now.duration_since(at) >= Self::REFRESH);
        let mut bulk = if refresh {
            let commands = Self::commands(host)?;
            self.refreshed = Some(now);
            self.identities.clear();
            Some(commands)
        } else {
            None
        };
        let mut current = HashMap::with_capacity(rows.len());
        let mut names = HashMap::with_capacity(rows.len());
        let mut classified = Vec::with_capacity(rows.len());
        for mut row in rows {
            let id = match self
                .identities
                .remove(&row.pid)
                .filter(|id| id.tag == row.command)
            {
                Some(id) => id,
                None => {
                    let args = match &mut bulk {
                        Some(commands) => commands.remove(&row.pid),
                        None => {
                            host.command("/bin/ps", &["-p", &row.pid.to_string(), "-o", "args="])
                        }
                    };
                    // A process may have exited between the two listings.
                    let Some(args) = args.filter(|s| !s.trim().is_empty()) else {
                        continue;
                    };
                    MacIdentity::from_args(row.command, &args)
                }
            };
            row.name.clone_from(&id.name);
            row.command = id.command.clone().unwrap_or_default();
            names.insert(row.pid, id.name.clone());
            let pid = row.pid;
            classified.push((row, id.provider.clone(), id.hidden));
            current.insert(pid, id);
        }
        self.identities = current;
        if self.identities.is_empty() {
            self.refreshed = None;
            return None;
        }
        Some((snapshot_classified(classified), names))
    }
}

fn hidden_consumer(name: &str, command: &str) -> bool {
    matches!(name, "ps" | "awk")
        || name.to_ascii_lowercase().contains("mlxtop")
        || command.to_ascii_lowercase().contains("mlxtop")
}

pub(crate) fn snapshot(rows: Vec<ProcessRow>) -> ProcessSnapshot {
    snapshot_classified(rows.into_iter().map(|row| {
        let provider = process_provider(&row.name, &row.command);
        let hidden = hidden_consumer(&row.name, &row.command);
        (row, provider, hidden)
    }))
}

fn snapshot_classified(
    rows: impl IntoIterator<Item = (ProcessRow, Option<String>, bool)>,
) -> ProcessSnapshot {
    let mut llm_count = 0;
    let mut llm_rss = 0;
    let mut llm_cpu = 0.0;
    let mut provider: Option<String> = None;
    let mut splash_cpu: Option<f64> = None;
    let mut consumers: Vec<Consumer> = Vec::new();
    let mut llm_processes: Vec<LlmProcess> = Vec::new();

    for (row, detected, hidden) in rows {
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
        if let Some(detected) = detected {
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

        if hidden {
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
        .map(|character| character.to_ascii_lowercase())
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
    // Normalize each executable once per process, not once per engine.
    let executable = command_tokens
        .first()
        .map(|first| normalize_process_token(first))
        .unwrap_or_default();
    let launcher = executable.starts_with("python")
        || matches!(
            executable.as_str(),
            "node" | "uv" | "uvx" | "sh" | "bash" | "zsh" | "env" | "conda" | "pipx"
        );
    let mut candidates = vec![normalize_process_token(name), executable];
    if launcher {
        candidates.extend(
            command_tokens
                .iter()
                .skip(1)
                .map(|token| normalize_process_token(token)),
        );
    }
    let executables = &candidates[..2];
    let llama = matches!(candidates[1].as_str(), "llama" | "llamaexe");
    let has = |marker: &str| {
        candidates
            .iter()
            .any(|token| token.contains(marker) && !token.contains("mlxtop"))
    };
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
    } else if executables.iter().any(|token| {
        matches!(
            token.as_str(),
            "tensorfold" | "tensorfoldnative" | "tensorfoldexe" | "tensorfoldnativeexe"
        )
    }) {
        "TensorFold"
    } else if executables.iter().any(|token| {
        matches!(
            token.as_str(),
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
    }) {
        "Strata"
    } else if executables.iter().any(|token| {
        // `basalt serve` runs the server, which starts `basalt --serve`
        // to hold the model.
        matches!(token.as_str(), "basalt" | "basaltexe")
    }) {
        "Basalt"
    } else if executables.iter().any(|token| {
        // `magnitude-service` serves the API on 10100 beside the
        // `magnitude` CLI and the desktop app (`magnitude-desktop` on
        // Linux); `magnitude-inference` and its role children hold the model.
        matches!(
            token.as_str(),
            "magnitude"
                | "magnitudeexe"
                | "magnitudeservice"
                | "magnitudeserviceexe"
                | "magnitudedesktop"
                | "magnitudedesktopexe"
                | "magnitudeinference"
                | "magnitudeinferenceexe"
        )
    }) {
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
        || (llama && matches!(command_tokens.get(1).copied(), Some("serve" | "server")))
    {
        "llama.cpp"
    } else if candidates.iter().any(|token| token == "mlxserve") {
        "mlx-serve"
    } else if has("sushi") {
        // sushi serves mlx-serve's monitoring API and gauges under `sushi:` names.
        "mlx-serve"
    } else if executables.iter().any(|token| token == "splash") {
        // Splash's Metal engine, `…/engine/splash`; its Python HTTP server names no runtime.
        "Splash"
    } else if has("mlxlm") {
        "mlx-lm"
    } else {
        return None;
    };
    Some(provider.into())
}
