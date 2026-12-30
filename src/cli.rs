// SPDX-License-Identifier: MIT
//! Command-line parsing and application startup.
use crate::app::App;
use crate::collector::Collector;
use crate::config::load_doctor_config;
use crate::config::{
    config_history, config_interval, config_path, load_config, Config, HISTORY_MAX, HISTORY_MIN,
    INTERVAL_MAX, INTERVAL_MIN,
};
use crate::host::Platform;
use crate::logging::{
    diagnostics_default_hint, diagnostics_log, init_diagnostics, install_panic_hook, log_field,
};
use crate::report::{write_doctor, write_static, PlainText};
use crate::terminal::{next_terminal_event, run_app, TerminalGuard};
use crate::update::update;
use crossterm::event::{DisableMouseCapture, EnableMouseCapture};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use std::io::{stdout, IsTerminal, Write};
use std::time::Duration;
use std::{env, io, thread};
pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

pub(crate) fn entry() {
    let _ = init_diagnostics();
    install_panic_hook();
    match run() {
        Ok(()) => diagnostics_log("INFO", "process_exit", "code=0"),
        Err(error) => {
            diagnostics_log(
                "ERROR",
                "process_error",
                format!("error={}", log_field(&error.to_string())),
            );
            eprintln!("mlxtop: {error}");
            std::process::exit(1);
        }
    }
}

/// What the command line asks for, after config defaults are applied.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CliAction {
    /// Print this text (version or help) and exit successfully.
    Print(String),
    Doctor {
        interval: u64,
        history: usize,
    },
    Run {
        interval: u64,
        history: usize,
        once: bool,
        /// The static report as one line of JSON, the snapshot `stream` writes.
        json: bool,
        /// Append every sample to this file as a JSON line.
        record: Option<std::path::PathBuf>,
    },
    /// Write a JSON snapshot of every sample to stdout, one line each.
    Stream {
        interval: u64,
        history: usize,
        record: Option<std::path::PathBuf>,
    },
    /// Sample with no screen and answer `/metrics`, `/snapshot` and
    /// `/health` on a loopback address.
    Serve {
        interval: u64,
        history: usize,
        record: Option<std::path::PathBuf>,
        listen: std::net::SocketAddr,
    },
    /// Read a recording back through today's rules and report what fires.
    Replay {
        path: std::path::PathBuf,
        inspect: bool,
        /// Judge it against the usual speeds kept in this file.
        baselines: Option<std::path::PathBuf>,
    },
    /// Forward an engine's requests through a loopback port and count them.
    Proxy {
        provider: &'static str,
        listen: std::net::SocketAddr,
        to: crate::proxy::Target,
    },
    /// Replace this binary with the newest release (`rc`: or release candidate).
    Update {
        rc: bool,
    },
}

pub(crate) fn help_text(platform: Platform) -> String {
    format!(
        "Usage: mlxtop [refresh-seconds] [options]\n       mlxtop stream [--interval N] [--schema 1]\n       mlxtop serve [--listen ADDR] [--interval N]\n       mlxtop doctor [--interval N]\n       mlxtop proxy ENGINE [--to URL] [--listen ADDR] [--learn-plan CONTEXTxSLOTS/KV]\n       mlxtop compare [--workload FILE] ENGINE MODEL PORT@CONTEXTxSLOTS/KV PORT@CONTEXTxSLOTS/KV\n       mlxtop update [--rc]\n       mlxtop replay FILE [--inspect] [--baselines KEPT]\n\n\
         stream writes the --json snapshot of every sample, a line each, until stopped\n\
         serve answers /metrics (Prometheus), /snapshot and /health on loopback only;\n\
         \x20 another machine reaches it with ssh -L {port}:127.0.0.1:{port} HOST\n\
         proxy listens on loopback port {proxy} for Ollama, LM Studio, mlx-lm, LocalAI,\n\
         \x20 Jan, GPT4All or Magnitude. Point your client at the proxy. It saves request\n\
         \x20 metadata locally. It never saves prompt or response bodies.\n\
         compare sends synthetic prompts to 2-4 local endpoints and saves timings.\n\
         \x20 Run mlxtop compare --help for an example.\n\
         update installs the latest release in place; --rc includes release candidates\n\
         replay reads a recording back through the detection rules and counts what fires;\n\
         \x20 --inspect opens the interactive timeline to compare samples and jump to issues\n\
         \x20 --baselines judges it against the usual speeds kept in KEPT, read only\n\
         Options:\n\
         \x20 -i, --interval N  refresh interval in seconds, 1–60 (default 1)\n\
         \x20 -n, --history N   chart and journal history, 20–3600 samples\n\
         \x20 --simulate-mac [CHIP [GiB]]  e.g. m4max 64. Use list for profiles\n\
         \x20 --simulate-nvidia MODEL COUNT  e.g. h100 4 or 2x4090,1xh100. Use list for profiles\n\
         \x20 --simulate-platform macos|linux|windows  target for simulation and replay\n\
         \x20 --simulate-recording FILE  play --record samples with --simulate-platform\n\
         \x20 --simulate-screen WxH  print one dashboard frame for UAT (e.g. 166x42)\n\
         \x20 --simulate-at POLL   start on a specific poll (1–48 for synthetic data)\n\
         \x20 -1, --once        static report\n\
         \x20 --json            static report as one line of JSON (schema {}, experimental)\n\
         \x20 --schema N        with --json or stream: stop unless the schema written is N\n\
         \x20 --record FILE     append every sample to FILE (one JSON line, about 3 KB, each)\n\
         \x20 --listen ADDR     serve's loopback address:port (default {listen})\n\
         \x20 -V, --version     show version\n\
         \x20 -h, --help        show help\n\
         Runtime selection: MLXTOP_PROVIDER, MLXTOP_PROVIDER_PORT, MLXTOP_PROVIDER_URL,\n\
         \x20 MLXTOP_PROVIDER_API_KEY, MLXTOP_USAGE_FILE (see mlxtop doctor)\n\
         Config file: {}\n\
         Diagnostics: {} (override with MLXTOP_LOG_PATH)\n\
         Usual speeds: {} (numbers only; \"baselines\": false keeps none)\n\n\
         Interactive keys: q quit · 1 overview · 2 processes · 3 journal · 4 advisor · 5 settings · tab views · arrows charts · +/- zoom · enter expand · drag borders to resize · x/X hide or show dashboards · L reset layout · {{/}} interval · space/p pause or resume · r reset · a acknowledge alarm · d diagnostics · i inspect history · u session summary · b what limits this server · ? help",
        crate::export::SCHEMA_VERSION,
        if platform == Platform::Windows {
            r"%USERPROFILE%\.config\mlxtop\config.json"
        } else {
            "~/.config/mlxtop/config.json"
        },
        diagnostics_default_hint(platform),
        match platform {
            Platform::MacOs => "~/Library/Application Support/mlxtop/baselines.json",
            Platform::Linux => "~/.local/state/mlxtop/baselines.json",
            Platform::Windows => r"%LOCALAPPDATA%\mlxtop\baselines.json",
        },
        port = crate::exporter::DEFAULT_LISTEN.port(),
        listen = crate::exporter::DEFAULT_LISTEN,
        proxy = crate::proxy::DEFAULT_LISTEN.port(),
    )
}

pub(crate) fn parse_args(
    args: &[String],
    config: &Config,
) -> Result<CliAction, Box<dyn std::error::Error>> {
    if let Some(("proxy", options)) = args
        .split_first()
        .map(|(first, rest)| (first.as_str(), rest))
    {
        return proxy_args(options);
    }
    if let Some(("update", options)) = args
        .split_first()
        .map(|(first, rest)| (first.as_str(), rest))
    {
        return match options {
            [] => Ok(CliAction::Update { rc: false }),
            [flag] if flag == "--rc" => Ok(CliAction::Update { rc: true }),
            [flag] if flag == "-h" || flag == "--help" => {
                Ok(CliAction::Print(help_text(Platform::current())))
            }
            // Name the word that is wrong, not a valid flag before it.
            options => {
                let wrong = options
                    .iter()
                    .find(|option| !matches!(option.as_str(), "--rc" | "-h" | "--help"))
                    .unwrap_or(&options[0]);
                Err(format!("unknown option for update: {wrong}").into())
            }
        };
    }
    if let Some(("replay", options)) = args
        .split_first()
        .map(|(first, rest)| (first.as_str(), rest))
    {
        let Some((path, mut rest)) = options.split_first() else {
            return Err("replay needs a recording: mlxtop replay FILE".into());
        };
        if matches!(path.as_str(), "-h" | "--help") {
            return Ok(CliAction::Print(help_text(Platform::current())));
        }
        if matches!(path.as_str(), "--inspect" | "--baselines") {
            return Err("replay needs a recording: mlxtop replay FILE".into());
        }
        let mut inspect = false;
        let mut baselines = None;
        while let Some((flag, tail)) = rest.split_first() {
            rest = tail;
            match flag.as_str() {
                "--inspect" if !inspect => inspect = true,
                "--baselines" if baselines.is_none() => {
                    let Some((kept, tail)) =
                        rest.split_first().filter(|(v, _)| !v.starts_with("--"))
                    else {
                        return Err("--baselines needs the file usual speeds are kept in".into());
                    };
                    baselines = Some(kept.into());
                    rest = tail;
                }
                _ => return Err(format!("unknown or duplicate option for replay: {flag}").into()),
            }
        }
        return Ok(CliAction::Replay {
            path: path.into(),
            inspect,
            baselines,
        });
    }
    let (mut interval, interval_rejected) = config_interval(config);
    let (mut history, history_rejected) = config_history(config);
    if interval_rejected {
        diagnostics_log(
            "WARN",
            "config_out_of_range",
            format!(
                "field=interval value={:?} allowed={INTERVAL_MIN}..={INTERVAL_MAX} using={interval}",
                config.interval
            ),
        );
    }
    if history_rejected {
        diagnostics_log(
            "WARN",
            "config_out_of_range",
            format!(
                "field=history value={:?} allowed={HISTORY_MIN}..={HISTORY_MAX} using={history}",
                config.history
            ),
        );
    }
    let mut once = false;
    let mut doctor = false;
    let mut stream = false;
    let mut serve = false;
    let mut listen = None;
    let mut json = false;
    let mut schema = None;
    let mut record = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "doctor" if i == 0 => doctor = true,
            "stream" if i == 0 => stream = true,
            "serve" if i == 0 => serve = true,
            "--listen" => {
                i += 1;
                let value = args.get(i).ok_or("missing listen address")?;
                listen = Some(crate::exporter::listen_address(value)?);
            }
            "--json" => json = true,
            "--schema" => {
                i += 1;
                let value = args.get(i).ok_or("missing schema")?;
                schema = Some(
                    value
                        .parse::<u32>()
                        .map_err(|_| format!("schema must be a whole number (got \"{value}\")"))?,
                );
            }
            "-i" | "--interval" => {
                i += 1;
                let value = args.get(i).ok_or("missing interval")?;
                interval = value.parse().map_err(|_| {
                    format!("interval must be a whole number of seconds (got \"{value}\")")
                })?;
            }
            "-n" | "--history" => {
                i += 1;
                let value = args.get(i).ok_or("missing history")?;
                history = value.parse().map_err(|_| {
                    format!("history must be a whole number of samples (got \"{value}\")")
                })?;
            }
            "-1" | "--once" => once = true,
            "--record" => {
                i += 1;
                record = Some(args.get(i).ok_or("missing recording file")?.into());
            }
            "-V" | "--version" => return Ok(CliAction::Print(format!("mlxtop {VERSION}"))),
            "-h" | "--help" => return Ok(CliAction::Print(help_text(Platform::current()))),
            value if !value.starts_with('-') && i == 0 => {
                interval = value
                    .parse()
                    .map_err(|_| format!("unknown command: {value}; see mlxtop --help"))?
            }
            value => return Err(format!("unknown option: {value}").into()),
        }
        i += 1;
    }
    if !(INTERVAL_MIN..=INTERVAL_MAX).contains(&interval) {
        return Err("interval must be between 1 and 60 seconds".into());
    }
    if !(HISTORY_MIN..=HISTORY_MAX).contains(&history) {
        return Err("history must be between 20 and 3600".into());
    }
    // A reader that wants another schema is told which one it would get.
    if let Some(wanted) = schema {
        if !json && !stream {
            return Err("--schema goes with --json or stream".into());
        }
        if wanted != crate::export::SCHEMA_VERSION {
            return Err(format!(
                "unsupported JSON schema {wanted}: this mlxtop writes schema {}",
                crate::export::SCHEMA_VERSION
            )
            .into());
        }
    }
    if listen.is_some() && !serve {
        return Err("--listen goes with serve".into());
    }
    if doctor {
        if once {
            return Err("doctor cannot be combined with --once".into());
        }
        if json {
            return Err("doctor cannot be combined with --json".into());
        }
        if record.is_some() {
            return Err("doctor cannot be combined with --record".into());
        }
        return Ok(CliAction::Doctor { interval, history });
    }
    if stream {
        // Every line is JSON already; a single report is --once --json.
        if once {
            return Err("stream cannot be combined with --once".into());
        }
        return Ok(CliAction::Stream {
            interval,
            history,
            record,
        });
    }
    if serve {
        // The JSON is at /snapshot; a single report is --once --json.
        if once || json {
            return Err("serve cannot be combined with --once or --json".into());
        }
        return Ok(CliAction::Serve {
            interval,
            history,
            record,
            listen: listen.unwrap_or(crate::exporter::DEFAULT_LISTEN),
        });
    }
    Ok(CliAction::Run {
        interval,
        history,
        once: once || json,
        json,
        record,
    })
}

/// `mlxtop proxy ENGINE [--to URL] [--listen ADDR]`.
fn proxy_args(options: &[String]) -> Result<CliAction, Box<dyn std::error::Error>> {
    let engines = crate::proxy::ENGINES.join(", ");
    let mut provider = None;
    let (mut listen, mut to) = (None, None);
    let mut i = 0;
    while i < options.len() {
        match options[i].as_str() {
            "-h" | "--help" => return Ok(CliAction::Print(help_text(Platform::current()))),
            "--listen" => {
                i += 1;
                let value = options.get(i).ok_or("missing listen address")?;
                listen = Some(
                    crate::exporter::listen_address(value)
                        .map_err(|error| error.replace("serve listens", "proxy listens"))?,
                );
            }
            "--to" => {
                i += 1;
                let value = options.get(i).ok_or("missing address to forward to")?;
                to = Some(crate::proxy::Target::parse(value)?);
            }
            value if value.starts_with('-') => {
                return Err(format!("unknown option for proxy: {value}").into())
            }
            value if provider.is_none() => {
                provider = Some(
                    crate::providers::canonical_provider(value)
                        .filter(|name| crate::provider_registry::is_proxy_eligible(name))
                        .ok_or_else(|| match crate::providers::canonical_provider(value) {
                            Some(name) => format!(
                                "{name} reports its requests itself and needs no proxy; proxy is for {engines}"
                            ),
                            None => format!("unknown engine: {value}; proxy is for {engines}"),
                        })?,
                );
            }
            value => return Err(format!("unknown option for proxy: {value}").into()),
        }
        i += 1;
    }
    let provider = provider
        .ok_or_else(|| format!("proxy needs an engine: mlxtop proxy ENGINE ({engines})"))?;
    Ok(CliAction::Proxy {
        provider,
        listen: listen.unwrap_or(crate::proxy::DEFAULT_LISTEN),
        to: to.unwrap_or_else(|| crate::proxy::Target::of(provider)),
    })
}

/// Take two samples `interval` apart, so rates are measured, and report:
/// as text, or as the JSON snapshot `stream` writes when `json` is set.
pub(crate) fn run_once(
    collector: &mut Collector,
    interval: Duration,
    json: bool,
    out: &mut dyn Write,
) -> io::Result<()> {
    if !crate::simulation::PREVIEW
        .get()
        .is_some_and(|p| p.immediate())
    {
        collector.sample();
        thread::sleep(interval);
    }
    let sample = collector.sample();
    if json {
        let snapshot = crate::export::snapshot(&sample, collector.platform, interval.as_secs());
        return crate::export::write_line(out, &snapshot);
    }
    if let Some(reason) = &collector.config_ignored {
        writeln!(
            out,
            "NOTE         config.json ignored, defaults used: {reason}"
        )?;
    }
    write_static(
        out,
        &sample,
        interval.as_secs(),
        collector.thresholds,
        collector.platform,
    )?;
    for line in &sample.trials.evidence {
        writeln!(out, "ADVISOR      {line}")?;
    }
    for line in crate::agent_turn::lines(&sample, &collector.timeline) {
        writeln!(out, "TURN         {line}")?;
    }
    // What limits this server, as far as one pass can know it.
    crate::report::write_limits(out, &crate::limits::of(collector))
}

/// JSON keeps standard output to JSON: a config file that was ignored is
/// said on standard error instead of in a NOTE line.
fn note_config_ignored(collector: &Collector) {
    if let Some(reason) = &collector.config_ignored {
        eprintln!("mlxtop: config.json ignored, defaults used: {reason}");
    }
}

pub(crate) fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args: Vec<String> = env::args().skip(1).collect();
    if args.first().is_some_and(|s| s == "compare") {
        return crate::compare::run(&args[1..]);
    }
    if args.first().is_some_and(|s| s == "proxy") {
        if let Some(i) = args.iter().position(|a| a == "--learn-plan") {
            let plan = args
                .get(i + 1)
                .and_then(|s| crate::compare::plan(s))
                .ok_or("expected --learn-plan CONTEXTxSLOTS/KV")?;
            args.drain(i..=i + 1);
            crate::compare::LEARN
                .set(plan)
                .map_err(|_| "duplicate plan")?;
        }
    }
    if args == ["--simulate-mac", "list"] {
        print!("{}", crate::simulation_mac::list());
        return Ok(());
    }
    if args == ["--simulate-nvidia", "list"] {
        println!("{}", crate::simulation::list());
        return Ok(());
    }
    let screen = if let Some(i) = args.iter().position(|a| a == "--simulate-screen") {
        args.remove(i);
        if i >= args.len() {
            return Err("expected --simulate-screen WIDTHxHEIGHT".into());
        }
        Some(args.remove(i))
    } else {
        None
    };
    let simulated = crate::simulation::Preview::parse(&mut args)?;
    if screen.is_some() && (simulated.is_none() || !args.is_empty()) {
        return Err(
            "use --simulate-screen with a simulation and without other output modes".into(),
        );
    }
    let mut config = if simulated.is_some()
        && (screen.is_some() || args.iter().any(|a| matches!(a.as_str(), "--once" | "-1")))
    {
        Config::default()
    } else if args.first().is_some_and(|arg| arg == "doctor") {
        load_doctor_config(&config_path())?
    } else {
        load_config()
    };
    if let Some(preview) = simulated {
        crate::simulation::PREVIEW
            .set(preview)
            .map_err(|_| "simulation already started")?;
        config.baselines = Some(false);
        if let Some(size) = screen {
            crate::simulation::screen(&size, &mut stdout().lock())?;
            return Ok(());
        }
    }
    let (interval, history, once, json) = match parse_args(&args, &config)? {
        CliAction::Print(text) => {
            println!("{text}");
            return Ok(());
        }
        CliAction::Doctor { interval, history } => {
            let mut collector = Collector::headless(history, config);
            collector.sample();
            thread::sleep(Duration::from_secs(interval));
            let sample = collector.sample();
            if !write_doctor(&mut PlainText(stdout().lock()), &sample)? {
                return Err(
                    "diagnostics found unavailable host counters or a failed runtime connection"
                        .into(),
                );
            }
            return Ok(());
        }
        CliAction::Update { rc } => return update(rc),
        CliAction::Replay {
            path,
            baselines,
            inspect,
        } => {
            if inspect {
                if !interactive_terminal() {
                    return Err("replay --inspect needs a terminal; use mlxtop replay FILE for a text report".into());
                }
                let inspector = crate::recording::inspect(&path, &config, baselines.as_deref())?;
                return interactive(config, |config| {
                    let mut app = App::with_sampler(
                        1,
                        config_history(&config).0,
                        config,
                        crate::sampler::Sampler::offline(),
                    );
                    app.inspector = Some(inspector);
                    app
                });
            }
            let thresholds = crate::config::Thresholds::from_config(&config);
            crate::recording::run(
                &path,
                thresholds,
                baselines.as_deref(),
                &mut PlainText(stdout().lock()),
            )?;
            return Ok(());
        }
        CliAction::Stream {
            interval,
            history,
            record,
        } => {
            if let Some(path) = record {
                crate::recording::start(&path)
                    .map_err(|error| format!("cannot record to {}: {error}", path.display()))?;
            }
            diagnostics_log(
                "INFO",
                "configuration",
                format!(
                    "interval_seconds={interval} history_limit={history} stream=true config_path={}",
                    config_path().display()
                ),
            );
            // A signal ends the stream between lines, never inside one.
            crate::terminal::stop_on_signals();
            let mut collector = Collector::headless(history, config);
            note_config_ignored(&collector);
            crate::export::stream(
                &mut collector,
                Duration::from_secs(interval),
                &mut PlainText(stdout().lock()),
                &crate::terminal::stop_requested,
            )?;
            return Ok(());
        }
        CliAction::Serve {
            interval,
            history,
            record,
            listen,
        } => {
            if let Some(path) = record {
                crate::recording::start(&path)
                    .map_err(|error| format!("cannot record to {}: {error}", path.display()))?;
            }
            diagnostics_log(
                "INFO",
                "configuration",
                format!(
                    "interval_seconds={interval} history_limit={history} serve=true config_path={}",
                    config_path().display()
                ),
            );
            let listener = crate::exporter::bind(listen)
                .map_err(|error| format!("cannot listen on {listen}: {error}"))?;
            let address = listener.local_addr()?;
            if let Some(reason) = crate::config::config_ignored() {
                eprintln!("mlxtop: config.json ignored, defaults used: {reason}");
            }
            eprintln!(
                "mlxtop: serving http://{address}/metrics, /snapshot and /health on loopback; Ctrl-C stops"
            );
            // A signal ends serving between requests, never inside one.
            crate::terminal::stop_on_signals();
            crate::exporter::serve(
                listener,
                Duration::from_secs(interval),
                move || Collector::headless(history, config),
                &crate::terminal::stop_requested,
            )?;
            return Ok(());
        }
        CliAction::Proxy {
            provider,
            listen,
            to,
        } => {
            let listener = crate::exporter::bind(listen)
                .map_err(|error| format!("cannot listen on {listen}: {error}"))?;
            let address = listener.local_addr()?;
            let engine = to.authority();
            diagnostics_log(
                "INFO",
                "proxy",
                format!("provider={provider} listen={address} to={engine}"),
            );
            eprintln!(
                "mlxtop: forwarding http://{address} to {provider} at http://{engine}; Ctrl-C stops"
            );
            eprintln!(
                "mlxtop: point the client at http://{address} in place of http://{engine}. Prompts and answers pass through and are not stored."
            );
            crate::terminal::stop_on_signals();
            crate::proxy::run(
                provider,
                listener,
                to,
                crate::proxy::State::path(provider),
                &crate::terminal::stop_requested,
            )?;
            return Ok(());
        }
        CliAction::Run {
            interval,
            history,
            once,
            json,
            record,
        } => {
            if let Some(path) = record {
                crate::recording::start(&path)
                    .map_err(|error| format!("cannot record to {}: {error}", path.display()))?;
            }
            (interval, history, once, json)
        }
    };

    diagnostics_log(
        "INFO",
        "configuration",
        format!(
            "interval_seconds={interval} history_limit={history} once={once} interactive={} config_path={}",
            io::stdin().is_terminal() && io::stdout().is_terminal(),
            config_path().display()
        ),
    );

    if once {
        let mut collector = Collector::headless(history, config);
        if json {
            note_config_ignored(&collector);
        }
        run_once(
            &mut collector,
            Duration::from_secs(interval),
            json,
            &mut PlainText(stdout().lock()),
        )?;
        return Ok(());
    }
    interactive(config, |config| {
        let mut app = App::new(interval, history, config);
        app.load_layout();
        app
    })
}

fn interactive_terminal() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

fn interactive(
    config: Config,
    build: impl FnOnce(Config) -> App,
) -> Result<(), Box<dyn std::error::Error>> {
    if !interactive_terminal() {
        return Err("run interactively, or use --once for a static report".into());
    }

    crate::terminal::stop_on_signals();
    crate::terminal::watch_for_a_lost_terminal();
    enable_raw_mode()?;
    let mut terminal_guard = TerminalGuard::new();
    // In raw mode and before crossterm reads input, which would take the
    // terminal's answer for key presses.
    if crate::app::follows_terminal(&config) {
        crate::terminal_background::detect();
    }
    let mut out = stdout();
    if config.mouse_capture() {
        execute!(
            out,
            EnterAlternateScreen,
            EnableMouseCapture,
            crossterm::cursor::Hide
        )?;
    } else {
        execute!(out, EnterAlternateScreen, crossterm::cursor::Hide)?;
    }
    // Older Windows consoles may only deliver individual keystrokes.
    let _ = execute!(out, crossterm::event::EnableBracketedPaste);
    crate::logging::set_tui_active(true);
    let backend = CrosstermBackend::new(out);
    let mut terminal = Terminal::new(backend)?;
    let mut app = build(config);
    // A terminal that goes away without SIGHUP (no controlling terminal)
    // leaves crossterm's reader spinning; end the run instead.
    let mut events = |timeout: Duration| {
        if !io::stdin().is_terminal() {
            crate::terminal::stop_flag().store(true, std::sync::atomic::Ordering::SeqCst);
        }
        next_terminal_event(timeout)
    };
    let result = run_app(&mut terminal, &mut app, &mut events);
    // The terminal's own pointer back before leaving.
    if let Some(request) = app.pointer_reset() {
        let _ = terminal.backend_mut().write_all(request.as_bytes());
    }
    let _ = execute!(
        terminal.backend_mut(),
        crossterm::event::DisableBracketedPaste
    );
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        crossterm::cursor::Show,
        DisableMouseCapture,
        LeaveAlternateScreen
    )?;
    terminal.show_cursor()?;
    terminal_guard.disarm();
    crate::logging::set_tui_active(false);
    crate::logging::report_deferred_panic();
    // What the run amounted to stays in the terminal after it closes.
    if app.collector.run.generating + app.collector.run.prefilling > 0.0 {
        let mut out = PlainText(stdout().lock());
        let _ = writeln!(out, "mlxtop session summary");
        for line in app.summary_lines() {
            let _ = writeln!(out, "  {line}");
        }
    }
    drop(app);
    result
}
