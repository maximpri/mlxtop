// SPDX-License-Identifier: MIT
//! What the sampling thread is doing, so the screen can say so while a
//! sample takes long.
//!
//! Sampling runs on its own thread and the screen never waits for it. But
//! a sample can take a second or more: reading where the runtime listens,
//! trying its ports one by one, asking a slow server. Until it ends the
//! screen has nothing new, and the heartbeat stands still. Each such step
//! is named here; the header shows it, with a spinner and how long it has
//! run, once it has taken `SHOWN_AFTER`.
//!
//! Steps are named on the thread that samples. The sampler installs the
//! handle the screen reads; on any other thread (tests, `mlxtop doctor`)
//! naming a step does nothing.
use std::cell::RefCell;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a step runs before the header names it: a sample's ordinary
/// steps end well before, and the header does not flicker.
pub(crate) const SHOWN_AFTER: Duration = Duration::from_millis(300);

type Current = Option<(String, Instant)>;

/// The step under way on the sampling thread.
#[derive(Clone, Debug, Default)]
pub(crate) struct Progress(Arc<Mutex<Current>>);

thread_local! {
    static INSTALLED: RefCell<Option<Progress>> = const { RefCell::new(None) };
}

impl Progress {
    /// Steps named on this thread from now on are this handle's.
    pub(crate) fn install(&self) {
        INSTALLED.with(|installed| *installed.borrow_mut() = Some(self.clone()));
    }

    /// The step under way and how long it has run, once that is
    /// `SHOWN_AFTER` or more.
    pub(crate) fn current(&self, now: Instant) -> Option<(String, Duration)> {
        let current = self.0.lock().ok()?;
        let (text, started) = current.as_ref()?;
        let running = now.saturating_duration_since(*started);
        (running >= SHOWN_AFTER).then(|| (text.clone(), running))
    }

    fn swap(&self, next: Current) -> Current {
        match self.0.lock() {
            Ok(mut current) => std::mem::replace(&mut *current, next),
            Err(_) => None,
        }
    }

    /// Sets the step directly: for tests of what the screen shows.
    #[cfg(test)]
    pub(crate) fn set(&self, text: &str, started: Instant) {
        self.swap(Some((text.to_owned(), started)));
    }
}

/// A step under way until dropped; the step it interrupted, if any, is
/// under way again after.
#[must_use = "the step ends when this is dropped"]
pub(crate) struct Step {
    progress: Option<Progress>,
    interrupted: Current,
}

impl Drop for Step {
    fn drop(&mut self) {
        if let Some(progress) = &self.progress {
            progress.swap(self.interrupted.take());
        }
    }
}

/// Names the step this thread starts now: `text()` is built only where the
/// screen can show it.
pub(crate) fn step(text: impl FnOnce() -> String) -> Step {
    let progress = INSTALLED.with(|installed| installed.borrow().clone());
    let interrupted = progress
        .as_ref()
        .and_then(|progress| progress.swap(Some((text(), Instant::now()))));
    Step {
        progress,
        interrupted,
    }
}

#[cfg(test)]
#[path = "tests/progress.rs"]
mod tests;
