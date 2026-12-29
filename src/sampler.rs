// SPDX-License-Identifier: MIT
//! Background collection and commands; the input/render thread never polls providers.
//! Under `mlxtop serve` there is no screen: each sample's snapshot goes to
//! the exporter's slot instead, and a request never waits for a sample.
use crate::collector::{Collector, CollectorView};
use crate::config::Config;
use crate::exporter::Latest;
use crate::logging::{diagnostics_log, log_field, panic_payload};
use std::panic::AssertUnwindSafe;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use std::{panic, thread};
pub(crate) enum SamplerCommand {
    SetPaused(bool),
    SetInterval(Duration),
    /// A shorter history drops the oldest samples on the next sample.
    SetHistory(usize),
    /// Settings saved a new config: new thresholds, and a new endpoint if `omx` changed.
    SetConfig(Box<Config>),
    Reset,
    /// Reset, and forget the usual speeds kept across runs for this machine.
    Forget,
    Stop,
}

pub(crate) struct Sampler {
    pub(crate) commands: Sender<SamplerCommand>,
    pub(crate) views: Receiver<CollectorView>,
    /// Overwritten on every sample so slow UI frames always receive the newest
    /// snapshot instead of the stale one queued in `views`.
    pub(crate) latest_view: Arc<Mutex<Option<CollectorView>>>,
    pub(crate) handle: Option<thread::JoinHandle<()>>,
    /// The step a sample is on, for the header while it takes long.
    pub(crate) progress: crate::progress::Progress,
}

/// Where each sample goes.
enum Output {
    /// The dashboard's one-slot channel: the collector and every history,
    /// for the screen to draw.
    Views(SyncSender<CollectorView>),
    /// `mlxtop serve`'s slot: the sample's JSON snapshot alone, for the
    /// exporter to answer from.
    Latest(Latest),
}

impl Sampler {
    /// An offline inspection never spawns a thread or polls a provider.
    pub(crate) fn offline() -> Self {
        Self {
            commands: mpsc::channel().0,
            views: mpsc::channel().1,
            latest_view: Default::default(),
            handle: None,
            progress: Default::default(),
        }
    }

    pub(crate) fn spawn(interval: Duration, history_limit: usize, config: Config) -> Self {
        diagnostics_log(
            "INFO",
            "sampler_start",
            format!(
                "interval_seconds={} history_limit={history_limit}",
                interval.as_secs()
            ),
        );
        Self::start(interval, move || Collector::new(history_limit, config))
    }

    /// Run `build`'s collector on the sampling thread. The collector is built
    /// there because its first host reads may block on slow commands.
    pub(crate) fn start(
        interval: Duration,
        build: impl FnOnce() -> Collector + Send + 'static,
    ) -> Self {
        // Only the newest snapshot is ever used: a terminal that stops
        // reading must not queue them without limit.
        let (view_tx, view_rx) = mpsc::sync_channel(1);
        Self::run(interval, build, Output::Views(view_tx), view_rx)
    }

    /// Sample with no screen, for `mlxtop serve`: each sample's snapshot
    /// replaces the one in `latest`, and no view is built.
    pub(crate) fn headless(
        interval: Duration,
        build: impl FnOnce() -> Collector + Send + 'static,
        latest: Latest,
    ) -> Self {
        // Nothing draws, so nothing is ever sent on the view channel.
        let (_, views) = mpsc::sync_channel(1);
        Self::run(interval, build, Output::Latest(latest), views)
    }

    fn run(
        interval: Duration,
        build: impl FnOnce() -> Collector + Send + 'static,
        output: Output,
        views: Receiver<CollectorView>,
    ) -> Self {
        let (command_tx, command_rx) = mpsc::channel();
        let progress = crate::progress::Progress::default();
        let shown = progress.clone();
        let latest_view: Arc<Mutex<Option<CollectorView>>> = Arc::default();
        let writer_slot = Arc::clone(&latest_view);
        let handle = thread::spawn(move || {
            shown.install();
            let mut collector = build();
            let mut interval = interval;
            crate::providers::set_poll_interval(interval);
            let mut paused = false;
            let mut next_sample = Instant::now();

            loop {
                if !paused && Instant::now() >= next_sample {
                    let started = Instant::now();
                    let sample = match panic::catch_unwind(AssertUnwindSafe(|| collector.sample()))
                    {
                        Ok(sample) => sample,
                        Err(payload) => {
                            diagnostics_log(
                                "ERROR",
                                "sampler_panic",
                                format!("message={}", log_field(&panic_payload(payload.as_ref()))),
                            );
                            break;
                        }
                    };
                    if crate::simulation::finished(sample.sequence) {
                        paused = true;
                    }
                    // Without a screen the Journal is not read: the notice
                    // goes where `serve` says where it listens.
                    match &output {
                        Output::Views(_) => collector.journal_baselines(),
                        Output::Latest(_) => {
                            if let Some(notice) = collector.baselines_notice() {
                                eprintln!("mlxtop: {notice}");
                            }
                        }
                    }
                    match &output {
                        Output::Views(view_tx) => {
                            let view = collector.view();
                            // Hold `writer_slot` across try_send + park so
                            // `try_recv_latest` drains both atomically and can
                            // never rewind from a newer parked frame to an older
                            // queued one.
                            let mut slot =
                                writer_slot.lock().unwrap_or_else(PoisonError::into_inner);
                            match view_tx.try_send(view) {
                                Ok(()) => {
                                    *slot = None;
                                }
                                // Channel is full: overwrite the latest slot so the UI
                                // consumes the newest frame instead of a stale one.
                                Err(mpsc::TrySendError::Full(newest)) => {
                                    *slot = Some(newest);
                                }
                                Err(mpsc::TrySendError::Disconnected(_)) => {
                                    drop(slot);
                                    diagnostics_log(
                                        "INFO",
                                        "sampler_stop",
                                        "reason=view_receiver_closed",
                                    );
                                    collector.save_baselines();
                                    break;
                                }
                            }
                        }
                        Output::Latest(latest) => latest.publish(crate::export::run_snapshot(
                            &collector,
                            &sample,
                            interval.as_secs(),
                        )),
                    }
                    // A fixed rate: "every 1s" means a sample each second,
                    // not a second after the last one finished.
                    next_sample = (started + interval).max(Instant::now());
                }

                let wait = if paused {
                    Duration::from_millis(100)
                } else {
                    next_sample
                        .saturating_duration_since(Instant::now())
                        .min(Duration::from_millis(100))
                };
                match command_rx.recv_timeout(wait) {
                    Ok(SamplerCommand::SetPaused(value)) => {
                        paused = value;
                        diagnostics_log("INFO", "sampler_paused", format!("paused={paused}"));
                        if !paused {
                            next_sample = Instant::now();
                        }
                    }
                    Ok(SamplerCommand::SetInterval(value)) => {
                        interval = value;
                        crate::providers::set_poll_interval(interval);
                        diagnostics_log(
                            "INFO",
                            "sampler_interval_changed",
                            format!("interval_seconds={}", interval.as_secs()),
                        );
                        next_sample = Instant::now() + interval;
                    }
                    Ok(SamplerCommand::SetHistory(limit)) => {
                        collector.history_limit = limit;
                        diagnostics_log(
                            "INFO",
                            "sampler_history_changed",
                            format!("history_limit={limit}"),
                        );
                    }
                    Ok(SamplerCommand::SetConfig(config)) => {
                        collector.apply_config(&config);
                        collector.apply_baselines(&config);
                        diagnostics_log("INFO", "sampler_config_changed", "source=settings");
                    }
                    Ok(SamplerCommand::Reset) => {
                        collector.reset();
                        diagnostics_log("INFO", "sampler_reset", "history_and_baselines_cleared");
                        next_sample = Instant::now();
                    }
                    Ok(SamplerCommand::Forget) => {
                        collector.forget_baselines();
                        collector.reset();
                        diagnostics_log("INFO", "sampler_reset", "kept_usual_speeds_forgotten");
                        next_sample = Instant::now();
                    }
                    // Quitting waits only briefly for this thread: the
                    // periodic saves are what keep usual speeds, this one
                    // only what came since the last.
                    Ok(SamplerCommand::Stop) => {
                        collector.save_baselines();
                        diagnostics_log("INFO", "sampler_stop", "reason=shutdown");
                        break;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        collector.save_baselines();
                        diagnostics_log("WARN", "sampler_stop", "reason=command_channel_closed");
                        break;
                    }
                }
            }
        });
        Self {
            commands: command_tx,
            views,
            latest_view,
            handle: Some(handle),
            progress,
        }
    }

    /// Take the newest unread view atomically, preferring any newer frame
    /// parked in `latest_view` over the older one waiting in `views`.
    pub(crate) fn try_recv_latest(&self) -> Result<CollectorView, mpsc::TryRecvError> {
        let mut slot = self
            .latest_view
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let parked = slot.take();
        let queued = self.views.try_recv();
        match (parked, queued) {
            (Some(newest), _) => Ok(newest),
            (None, other) => other,
        }
    }

    pub(crate) fn send(&self, command: SamplerCommand) {
        let _ = self.commands.send(command);
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        let _ = self.commands.send(SamplerCommand::Stop);
        if let Some(handle) = self.handle.take() {
            // A sample in flight may be waiting on a runtime: quit does not
            // wait for it; process exit ends the thread.
            let waited = Instant::now();
            while !handle.is_finished() && waited.elapsed() < Duration::from_millis(300) {
                thread::sleep(Duration::from_millis(5));
            }
            if !handle.is_finished() {
                diagnostics_log("INFO", "sampler_stop", "reason=abandoned_mid_sample");
                return;
            }
            if let Err(payload) = handle.join() {
                diagnostics_log(
                    "ERROR",
                    "sampler_thread_panic",
                    format!("message={}", log_field(&panic_payload(payload.as_ref()))),
                );
            }
        }
    }
}
