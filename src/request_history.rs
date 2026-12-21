// SPDX-License-Identifier: MIT
//! Compact operator view of sampled request load; never a billing ledger.
use crate::domain;
use crate::domain::Sample;
use std::collections::VecDeque;
use std::time::SystemTime;

pub(crate) const HISTORY_LIMIT: usize = 240;

#[derive(Clone)]
pub(crate) struct Entry {
    pub(crate) number: u64,
    pub(crate) usage: domain::RequestUsage,
    pub(crate) last_seen: SystemTime,
    pub(crate) output_speed: Option<OutputSpeed>,
    /// Where the request's time went, as polls saw it.
    pub(crate) timing: Timing,
    pub(crate) from_arrival: bool,
    pub(crate) finished_at: Option<SystemTime>,
    /// The conversation it belongs to, as `conversations` infers it once its
    /// prompt size is known.
    pub(crate) conversation: Option<u64>,
    /// Seconds its prompt phase has now gone without a token read; zero
    /// while it reads, answers or waits in the runtime's queue.
    pub(crate) still: f64,
    /// Seconds reading its prompt would take with the model to itself: the
    /// part the cache does not hold, at the speed this server reads prompts
    /// ([`History::prefill_rate`]). Kept from before its first token.
    pub(crate) alone: Option<f64>,
}

impl Entry {
    /// In the prompt phase with no token read for `WAITING_AFTER` or more:
    /// waiting for the model, not reading.
    pub(crate) fn stalled(&self) -> bool {
        self.still >= WAITING_AFTER
    }

    /// Before its first token and not being read: in the runtime's queue,
    /// or stalled in its prompt phase.
    pub(crate) fn waiting(&self) -> bool {
        !self.usage.completed && (self.usage.queued || self.stalled())
    }

    /// Seconds its first token was held up: its wait in the queue or with
    /// nothing read, or, where its prompt was read beside others, the time
    /// to its first token beyond what reading it alone takes.
    pub(crate) fn lost_before_first_token(&self) -> f64 {
        let beyond = self
            .alone
            .map_or(0.0, |alone| (self.timing.first_token() - alone).max(0.0));
        self.timing.waited().max(beyond)
    }

    /// Whether its first token has been held up long: ten seconds or more of
    /// waiting, or ten seconds or more to it and `SHARED_FACTOR` times what
    /// reading the prompt alone takes, its prompt read beside others.
    pub(crate) fn long_first_token_wait(&self) -> bool {
        let first = self.timing.first_token();
        self.timing.waited() >= LONG_WAIT
            || self
                .alone
                .is_some_and(|alone| first >= LONG_WAIT && first >= SHARED_FACTOR * alone)
    }
}

/// A runtime id that numbers requests in arrival order, as Splash's do.
fn arrival_number(id: &str) -> Option<u64> {
    id.parse().ok()
}

/// How many times what reading a prompt alone takes its first token may
/// take before the wait is news: up to twice is sharing the model.
pub(crate) const SHARED_FACTOR: f64 = 2.0;

/// Prompt-reading speeds kept for [`History::prefill_rate`]: two minutes of
/// polls.
const PREFILL_RATES: usize = 120;

/// A request in the prompt phase whose count of tokens read has not moved
/// for this many seconds is waiting, not reading.
pub(crate) const WAITING_AFTER: f64 = 5.0;

/// A request that has waited this long for its first token is news: the
/// verdict says so, and the sessions panel turns its wait yellow.
pub(crate) const LONG_WAIT: f64 = 10.0;

/// Seconds a request spent waiting, reading its prompt and writing its
/// answer. Each poll's interval goes to the phase the request was in at the
/// start of it, so each part is accurate to one poll. Waiting is the
/// runtime's queue (`queued`) and the prompt phase while no token was read
/// (`stalled`): five requests sharing a model sit in "prefill" for a minute
/// with their count at zero, which is waiting for a turn, not reading.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Timing {
    pub(crate) queued: f64,
    /// Seconds in the prompt phase with no token read, counted from the
    /// start of the stretch once it has lasted `WAITING_AFTER`.
    pub(crate) stalled: f64,
    pub(crate) prefill: f64,
    pub(crate) decode: f64,
}

impl Timing {
    /// Seconds it was not being worked on before its first token: in the
    /// queue, or in the prompt phase with nothing read.
    pub(crate) fn waited(&self) -> f64 {
        self.queued + self.stalled
    }

    /// Time to its first token: waiting, then reading the prompt.
    pub(crate) fn first_token(&self) -> f64 {
        self.waited() + self.prefill
    }

    pub(crate) fn total(&self) -> f64 {
        self.first_token() + self.decode
    }

    fn add(&mut self, usage: &domain::RequestUsage, seconds: f64) {
        if !seconds.is_finite() || seconds <= 0.0 {
            return;
        }
        if usage.queued {
            self.queued += seconds;
        } else if usage.prefilled.is_some() {
            self.prefill += seconds;
        } else if usage.output.is_some() {
            self.decode += seconds;
        }
    }
}

/// Whether `usage` is in the prompt phase: listed, not queued, with a count
/// of prompt tokens read (zero included).
fn in_prompt(usage: &domain::RequestUsage) -> bool {
    !usage.completed && !usage.queued && usage.prefilled.is_some()
}

#[derive(Clone, Copy)]
pub(crate) struct OutputSpeed {
    pub(crate) tps: f64,
    pub(crate) observed_at: SystemTime,
    pub(crate) completed: bool,
}

pub(crate) fn observed_output_speed(
    usage: &domain::RequestUsage,
    observed_at: SystemTime,
) -> Option<OutputSpeed> {
    let tps = usage
        .output_tps
        .filter(|tps| tps.is_finite() && *tps >= 0.0)?;
    Some(OutputSpeed {
        tps,
        observed_at,
        completed: usage.completed,
    })
}

#[derive(Clone, Default)]
pub(super) struct History {
    /// Per-request prefill rates in tenths of a token/s, aligned with prefill_history.
    pub(crate) prefill_requests: VecDeque<Vec<(String, u64)>>,
    pub(crate) entries: VecDeque<Entry>,
    pub(crate) next_number: u64,
    /// The conversations the requests were inferred to belong to.
    pub(crate) conversations: crate::conversations::Tracker,
    /// The sample being observed has one request in the prompt phase and a
    /// live prefill speed: that prompt is being read, whatever its counter
    /// says (some runtimes move it a chunk at a time).
    lone_reader: bool,
    /// The runtime has listed a running request with its cached count. Where
    /// it never does, a count is only known once a request has ended (from
    /// the runtime's totals, or a usage record), so a request without one
    /// is the rule; only where running requests carry theirs is one without
    /// it a gap worth words in prompt load.
    pub(crate) cache_reported: bool,
    /// Since when each request the runtime counts as waiting but does not
    /// list has waited, the oldest first: its queue, as a queue serves it.
    pub(crate) unlisted: VecDeque<SystemTime>,
    /// The runtime's live prompt-reading speeds, the latest last.
    prefill_rates: VecDeque<f64>,
}

pub(crate) fn same_request(a: &domain::RequestUsage, b: &domain::RequestUsage) -> bool {
    if a.id != b.id || a.provider != b.provider {
        return false;
    }
    // The proxy assigns a session and sequence before the upstream model
    // is known. A reply can resolve a missing model or expand an alias.
    // Native runtimes can reuse IDs across models, so keep their scope.
    a.model == b.model
        || a.id
            .strip_prefix("proxy-")
            .and_then(|id| id.split_once('-'))
            .is_some_and(|(session, sequence)| {
                session.parse::<u64>().is_ok() && sequence.parse::<u64>().is_ok()
            })
}

impl History {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn latest_for(&self, sample: &Sample) -> Option<(&domain::RequestUsage, SystemTime)> {
        self.entries
            .iter()
            .rev()
            .find(|entry| {
                entry.usage.provider == sample.llm_provider && entry.usage.model == sample.llm_model
            })
            .map(|entry| (&entry.usage, entry.last_seen))
    }

    /// Where a request's time went, once polls have seen it.
    pub fn timing(&self, request: &domain::RequestUsage) -> Option<Timing> {
        self.entry_for(request)
            .map(|entry| entry.timing)
            .filter(|timing| timing.total() > 0.0)
    }

    /// The total times of the requests that finished most recently, up to
    /// twenty, oldest first: every request the history knows that `listed`
    /// no longer has, other than `except`.
    pub(crate) fn finished_totals(
        &self,
        listed: &[domain::RequestUsage],
        except: &domain::RequestUsage,
    ) -> Vec<f64> {
        self.totals_where(listed, except, |_| true)
    }

    /// `finished_totals` of `except`'s own conversation, when that conversation has
    /// finished five requests or more: two conversations differ in how long
    /// their turns take, so a request is long against its own. Otherwise
    /// every conversation's, as before.
    pub(crate) fn conversation_totals(
        &self,
        listed: &[domain::RequestUsage],
        except: &domain::RequestUsage,
    ) -> Vec<f64> {
        let conversation = self.entry_for(except).and_then(|entry| entry.conversation);
        let own = self.totals_where(listed, except, |entry| {
            conversation.is_some() && entry.conversation == conversation
        });
        if own.len() >= 5 {
            own
        } else {
            self.finished_totals(listed, except)
        }
    }

    fn totals_where(
        &self,
        listed: &[domain::RequestUsage],
        except: &domain::RequestUsage,
        include: impl Fn(&Entry) -> bool,
    ) -> Vec<f64> {
        self.finished_where(listed, except, include)
            .into_iter()
            .map(|timing| timing.total())
            .collect()
    }

    /// The timings of the requests that finished most recently, up to
    /// twenty, oldest first, among those `include` takes.
    fn finished_where(
        &self,
        listed: &[domain::RequestUsage],
        except: &domain::RequestUsage,
        include: impl Fn(&Entry) -> bool,
    ) -> Vec<Timing> {
        let mut timings: Vec<Timing> = self
            .entries
            .iter()
            .rev()
            .filter(|entry| {
                !entry.usage.queued
                    && !same_request(&entry.usage, except)
                    && !listed.iter().any(|now| same_request(now, &entry.usage))
                    && include(entry)
            })
            .map(|entry| entry.timing)
            .filter(|timing| timing.total() > 0.0)
            .take(20)
            .collect();
        timings.reverse();
        timings
    }

    /// How long the requests before `except` waited for the model (queue,
    /// and prompt phase with nothing read): its own conversation's, once that
    /// conversation has finished five, else every conversation's. Where most requests
    /// wait, a long wait is the usual one; a request stands out against it.
    pub(crate) fn conversation_waits(
        &self,
        listed: &[domain::RequestUsage],
        except: &domain::RequestUsage,
    ) -> Vec<f64> {
        let conversation = self.entry_for(except).and_then(|entry| entry.conversation);
        let own = self.finished_where(listed, except, |entry| {
            conversation.is_some() && entry.conversation == conversation
        });
        let timings = if own.len() >= 5 {
            own
        } else {
            self.finished_where(listed, except, |_| true)
        };
        timings.into_iter().map(|timing| timing.waited()).collect()
    }

    /// Who took the room a cache miss lost: the largest prompt another
    /// lettered conversation sent between the request with runtime id `id` and
    /// the one before it in its own conversation, as `B's 45.7k prompt`. `None`
    /// without that evidence (no conversation, no earlier request of it, nothing
    /// from another conversation between them).
    pub(crate) fn room_taken_before(&self, id: &str) -> Option<String> {
        let index = self
            .entries
            .iter()
            .rposition(|entry| entry.usage.id == id)?;
        let conversation = self.entries[index].conversation?;
        let previous = self
            .entries
            .iter()
            .take(index)
            .rposition(|entry| entry.conversation == Some(conversation))?;
        let (letter, prompt) = self
            .entries
            .iter()
            .take(index)
            .skip(previous + 1)
            .filter(|entry| {
                entry
                    .conversation
                    .is_some_and(|other| other != conversation)
            })
            .filter_map(|entry| {
                let letter = self
                    .conversations
                    .get(entry.conversation?)?
                    .letter
                    .clone()?;
                Some((letter, entry.usage.prompt))
            })
            .max_by_key(|(_, prompt)| *prompt)?;
        Some(format!(
            "{letter}'s {} prompt",
            crate::formatting::compact_tokens(prompt)
        ))
    }

    /// What a person reads a request by: its place in arrival order since
    /// mlxtop started, `#14`, the same on every panel. A runtime's own id is
    /// a hash nobody can relate to; it stays in exports.
    /// With several conversations, a request also carries its conversation's letter,
    /// `A·14`, so the panels say which conversation it belongs to.
    pub(crate) fn name(&self, request: &domain::RequestUsage) -> String {
        self.entry_for(request)
            .map_or_else(|| "#?".into(), |entry| self.entry_name(entry))
    }

    /// `name` for an entry of this history: plain `#1`, `#2`, … without
    /// guessed cross-panel session letters.
    pub(crate) fn entry_name(&self, entry: &Entry) -> String {
        format!("#{}", entry.number)
    }

    /// The letter of the conversation `request` was inferred to belong
    /// to, once that conversation has a lane of its own (`A`); `None` for a side
    /// call or a request whose size is not known yet.
    pub(crate) fn conversation_letter(&self, request: &domain::RequestUsage) -> Option<String> {
        self.entry_for(request)
            .and_then(|entry| entry.conversation)
            .and_then(|conversation| self.conversations.get(conversation))
            .and_then(|conversation| conversation.letter.clone())
    }

    /// Whether `request` opens its conversation: the first request of its
    /// inferred conversation (a side call is a conversation of its own). Its prompt is
    /// new to the cache, so a low reuse is expected there, not a loss. A
    /// request with no conversation inferred yet is not assumed to open one.
    pub(crate) fn opens_conversation(&self, request: &domain::RequestUsage) -> bool {
        let Some(conversation) = self.entry_for(request).and_then(|entry| entry.conversation)
        else {
            return false;
        };
        let number = self.entry_for(request).map_or(0, |entry| entry.number);
        !self
            .entries
            .iter()
            .any(|other| other.conversation == Some(conversation) && other.number < number)
    }

    /// `name` for a request known only by its runtime id.
    pub(crate) fn name_of_id(&self, id: &str) -> String {
        self.entries
            .iter()
            .rev()
            .find(|entry| entry.usage.id == id)
            .map_or_else(|| "#?".into(), |entry| self.entry_name(entry))
    }

    /// Every request on the sessions panel's timeline as of `now`: those
    /// that ended in the last `conversations::WINDOW`, and those still `running`,
    /// which end at `now`.
    pub(crate) fn stretches(
        &self,
        now: SystemTime,
        running: impl Fn(&domain::RequestUsage) -> bool,
    ) -> Vec<crate::conversations::Stretch> {
        let from = now.checked_sub(crate::conversations::WINDOW).unwrap_or(now);
        self.entries
            .iter()
            .filter_map(|entry| {
                let running = running(&entry.usage);
                let end = if running {
                    now
                } else {
                    entry.finished_at.unwrap_or(entry.last_seen)
                };
                (end >= from).then(|| crate::conversations::Stretch {
                    waiting_now: running && entry.waiting(),
                    held_back: (running
                        && in_prompt(&entry.usage)
                        && !entry.waiting()
                        && entry.long_first_token_wait())
                    .then(|| entry.timing.first_token()),
                    ..crate::conversations::Stretch::ending(
                        entry.conversation,
                        &entry.usage.id,
                        end.min(now),
                        entry.timing,
                        running,
                    )
                })
            })
            .collect()
    }

    /// The conversation of the request known by the runtime id `id`.
    pub(crate) fn conversation_of_id(&self, id: &str) -> Option<u64> {
        self.entries
            .iter()
            .rev()
            .find(|entry| entry.usage.id == id)
            .and_then(|entry| entry.conversation)
    }

    pub(crate) fn entry_for(&self, request: &domain::RequestUsage) -> Option<&Entry> {
        self.entries
            .iter()
            .rev()
            .find(|entry| same_request(&entry.usage, request))
    }

    pub fn observe_sample(&mut self, previous: Option<&Sample>, sample: &Sample) {
        if !sample.llm_fresh() {
            for usage in sample.llm_requests.iter().filter(|usage| usage.completed) {
                self.observe_one(usage, false);
            }
            return;
        }
        let contiguous = previous.filter(|before| {
            before.llm_fresh()
                && before.llm_provider == sample.llm_provider
                && before.llm_model == sample.llm_model
        });
        if contiguous.is_some_and(|before| {
            before
                .llm_observed_at
                .zip(sample.llm_observed_at)
                .is_some_and(|(old, new)| new <= old)
        }) {
            return;
        }
        let active_listed = sample
            .llm_requests
            .iter()
            .filter(|request| !request.queued && !request.completed)
            .count() as u64;
        let complete_roster = sample.llm_active_requests == Some(active_listed);
        for entry in &mut self.entries {
            let was_present = contiguous.is_some_and(|before| {
                before
                    .llm_requests
                    .iter()
                    .any(|r| same_request(r, &entry.usage))
            });
            let ended = was_present
                && !entry.usage.queued
                && !sample
                    .llm_requests
                    .iter()
                    .any(|r| same_request(r, &entry.usage));
            // The poll it ended in counts too, in the phase it was last
            // seen in, as every poll before it did: without it a short
            // answer reads a second or two short of the queue's bar.
            if ended && !entry.usage.completed && entry.finished_at.is_none() {
                if let Some(gap) = sample
                    .llm_observed_at
                    .and_then(|now| now.duration_since(entry.last_seen).ok())
                {
                    // One that ended while stalled was still waiting.
                    if entry.stalled() {
                        entry.timing.stalled += gap.as_secs_f64();
                    } else {
                        entry.timing.add(&entry.usage, gap.as_secs_f64());
                    }
                }
            }
            if ended && complete_roster {
                entry.finished_at.get_or_insert(entry.last_seen);
            }
        }
        let first_new = self.next_number;
        self.lone_reader = sample.llm_prefill_tps_live
            && sample
                .llm_requests
                .iter()
                .filter(|request| in_prompt(request))
                .count()
                == 1;
        for usage in &sample.llm_requests {
            let duplicate =
                usage
                    .observed_at
                    .zip(self.entry_for(usage))
                    .is_some_and(|(at, entry)| {
                        entry.usage.observed_at.is_some()
                            && (at < entry.last_seen || (at == entry.last_seen && !usage.completed))
                    });
            if duplicate {
                continue;
            }
            let consecutive = contiguous
                .is_some_and(|before| before.llm_requests.iter().any(|r| same_request(r, usage)));
            if consecutive {
                self.observe(std::slice::from_ref(usage));
            } else {
                self.observe_one(usage, false);
            }
        }
        self.lone_reader = false;
        let saw_arrival = contiguous.is_some_and(|before| {
            before.llm_active_requests == Some(0) && before.llm_waiting_requests == Some(0)
        });
        if saw_arrival {
            for entry in self
                .entries
                .iter_mut()
                .rev()
                .take_while(|e| e.number > first_new)
            {
                entry.from_arrival = entry.usage.queued && entry.usage.observed_at.is_some();
            }
        }
        self.observe_prefill_rate(sample);
        self.observe_unlisted(sample, first_new);
    }

    /// Keeps the runtime's live prompt-reading speed, and gives each request
    /// before its first token what reading its prompt alone would take.
    fn observe_prefill_rate(&mut self, sample: &Sample) {
        if let Some(rate) = sample
            .llm_prefill_tps
            .filter(|rate| sample.llm_prefill_tps_live && rate.is_finite() && *rate > 0.0)
        {
            self.prefill_rates.push_back(rate);
            while self.prefill_rates.len() > PREFILL_RATES {
                self.prefill_rates.pop_front();
            }
        }
        let Some(rate) = self.prefill_rate() else {
            return;
        };
        for usage in sample
            .llm_requests
            .iter()
            .filter(|usage| !usage.completed && (usage.queued || usage.prefilled.is_some()))
            .filter(|usage| usage.prompt > 0)
        {
            let read = usage.prompt.saturating_sub(usage.cached.unwrap_or(0));
            if let Some(entry) = self
                .entries
                .iter_mut()
                .rev()
                .find(|entry| same_request(&entry.usage, usage))
            {
                entry.alone = Some(read as f64 / rate);
            }
        }
    }

    /// The speed this server reads prompts at: the upper quartile of its
    /// live speeds over the last two minutes, once five are known. The
    /// runtime's speed is its total over every prompt being read, so it is
    /// what one prompt gets with the model to itself.
    pub(crate) fn prefill_rate(&self) -> Option<f64> {
        if self.prefill_rates.len() < 5 {
            return None;
        }
        let mut rates: Vec<f64> = self.prefill_rates.iter().copied().collect();
        rates.sort_by(f64::total_cmp);
        rates.get(rates.len() * 3 / 4).copied()
    }

    /// Times the requests the runtime counts as waiting but does not list
    /// (Splash lists only the requests it runs), oldest first. A new request
    /// listed as one of them leaves gives that request its wait, so the wait
    /// is neither lost nor counted twice. Which one it was: where the
    /// runtime numbers its requests in arrival order, as many waited before
    /// it as there are numbers below its own never listed; else the oldest.
    /// A new request numbered below one already listed arrived before it,
    /// so it was waiting, even where another took its place in the count.
    fn observe_unlisted(&mut self, sample: &Sample, first_new: u64) {
        let (Some(now), Some(waiting)) = (sample.llm_observed_at, sample.llm_waiting_requests)
        else {
            self.unlisted.clear();
            return;
        };
        let listed = sample
            .llm_requests
            .iter()
            .filter(|usage| usage.queued && !usage.completed)
            .count() as u64;
        let unlisted = usize::try_from(waiting.saturating_sub(listed)).unwrap_or(usize::MAX);
        let listed_before = self
            .entries
            .iter()
            .filter(|entry| entry.number <= first_new)
            .filter_map(|entry| arrival_number(&entry.usage.id))
            .max();
        let overtaken = self
            .entries
            .iter()
            .filter(|entry| entry.number > first_new && !entry.usage.completed)
            .filter_map(|entry| arrival_number(&entry.usage.id))
            .filter(|number| listed_before.is_some_and(|before| *number < before))
            .count();
        let mut leaving = self
            .unlisted
            .len()
            .saturating_sub(unlisted)
            .max(overtaken.min(self.unlisted.len()));
        if leaving > 0 {
            let seen: std::collections::BTreeSet<u64> = self
                .entries
                .iter()
                .filter_map(|entry| arrival_number(&entry.usage.id))
                .collect();
            // The earliest request still listed from before: requests older
            // than it are not waiting.
            let oldest = sample
                .llm_requests
                .iter()
                .filter(|usage| {
                    self.entry_for(usage)
                        .is_some_and(|entry| entry.number <= first_new)
                })
                .filter_map(|usage| arrival_number(&usage.id))
                .min();
            let mut new: Vec<(Option<u64>, usize)> = self
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.number > first_new && !entry.usage.completed)
                .map(|(index, entry)| (arrival_number(&entry.usage.id), index))
                .collect();
            new.sort();
            for (number, index) in new {
                if leaving == 0 || self.unlisted.is_empty() {
                    break;
                }
                let ahead = match (number, oldest) {
                    (Some(number), Some(oldest)) if number > oldest && number - oldest <= 1_000 => {
                        (oldest + 1..number)
                            .filter(|earlier| !seen.contains(earlier))
                            .count()
                    }
                    _ => 0,
                };
                let at = ahead.min(self.unlisted.len() - 1);
                if let Some(since) = self.unlisted.remove(at) {
                    if let Ok(waited) = now.duration_since(since) {
                        self.entries[index].timing.queued += waited.as_secs_f64();
                    }
                }
                leaving -= 1;
            }
            // Those that left without being listed.
            for _ in 0..leaving {
                self.unlisted.pop_front();
            }
        }
        while self.unlisted.len() < unlisted {
            self.unlisted.push_back(now);
        }
    }

    /// How long each request the runtime counts as waiting but does not
    /// list has waited at `now`, the longest first.
    pub(crate) fn unlisted_waits(&self, now: SystemTime) -> Vec<f64> {
        self.unlisted
            .iter()
            .filter_map(|since| now.duration_since(*since).ok())
            .map(|waited| waited.as_secs_f64())
            .collect()
    }

    pub fn observe(&mut self, requests: &[domain::RequestUsage]) {
        for usage in requests {
            self.observe_one(usage, true);
        }
    }

    fn observe_one(&mut self, usage: &domain::RequestUsage, consecutive: bool) {
        let lone_reader = self.lone_reader;
        self.cache_reported |= usage.cached.is_some() && !usage.completed;
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| same_request(&entry.usage, usage))
        {
            // Retained provider responses and repeated file reads do not
            // refresh an observation's age.
            let seen = usage.observed_at.unwrap_or(entry.last_seen);
            // In the prompt phase at both ends of the interval with the
            // same count of tokens read: nothing of the prompt was read.
            let still = in_prompt(&entry.usage)
                && in_prompt(usage)
                && entry.usage.prefilled == usage.prefilled
                && !lone_reader;
            if !consecutive {
                entry.from_arrival = false;
                entry.still = 0.0;
            } else if !entry.usage.completed {
                let elapsed = seen
                    .duration_since(entry.last_seen)
                    .map_or(0.0, |gap| gap.as_secs_f64());
                if still && elapsed.is_finite() && elapsed > 0.0 {
                    // Until the stretch has lasted `WAITING_AFTER` it counts
                    // as reading; once it has, all of it was waiting.
                    let was = entry.stalled();
                    entry.still += elapsed;
                    if was {
                        entry.timing.stalled += elapsed;
                    } else if entry.stalled() {
                        let counted = (entry.still - elapsed).min(entry.timing.prefill);
                        entry.timing.prefill -= counted;
                        entry.timing.stalled += counted + elapsed;
                    } else {
                        entry.timing.prefill += elapsed;
                    }
                } else {
                    entry.timing.add(&entry.usage, elapsed);
                }
            }
            if !still {
                entry.still = 0.0;
            }
            entry.last_seen = seen;
            entry.finished_at = usage.completed.then_some(seen);
            if let Some(speed) = observed_output_speed(usage, entry.last_seen) {
                entry.output_speed = Some(speed);
            }
            // A count seen once (while its prompt was read, or from the
            // runtime's totals as it ended) stays known.
            let cached = entry.usage.cached;
            let ttft = entry.usage.ttft_ms;
            let reasoning = entry.usage.reasoning_tokens;
            let first_visible = entry.usage.first_visible_token_ms;
            let finish_reason = entry.usage.finish_reason.clone();
            entry.usage = usage.clone();
            if entry.usage.cached.is_none() {
                entry.usage.cached = cached;
            }
            if entry.usage.ttft_ms.is_none() {
                entry.usage.ttft_ms = ttft;
            }
            if entry.usage.reasoning_tokens.is_none() {
                entry.usage.reasoning_tokens = reasoning;
            }
            if entry.usage.first_visible_token_ms.is_none() {
                entry.usage.first_visible_token_ms = first_visible;
            }
            if entry.usage.finish_reason.is_none() {
                entry.usage.finish_reason = finish_reason;
            }
            // A request joins its conversation once its size is known, and keeps
            // the conversation active while it is in the server.
            match entry.conversation {
                Some(conversation) => self.conversations.touch(conversation, seen),
                None if entry.usage.prompt > 0 => {
                    entry.conversation = Some(self.conversations.join(entry.usage.prompt, seen));
                }
                None => {}
            }
            if let Some((conversation, tools)) =
                entry.conversation.zip(entry.usage.tools.as_deref())
            {
                self.conversations.note_tools(conversation, tools);
            }
        } else {
            self.next_number = self.next_number.saturating_add(1);
            let last_seen = usage.observed_at.unwrap_or_else(SystemTime::now);
            self.entries.push_back(Entry {
                number: self.next_number,
                usage: usage.clone(),
                last_seen,
                output_speed: observed_output_speed(usage, last_seen),
                timing: Timing::default(),
                from_arrival: false,
                finished_at: usage.completed.then_some(last_seen),
                conversation: (usage.prompt > 0)
                    .then(|| self.conversations.join(usage.prompt, last_seen)),
                still: 0.0,
                alone: None,
            });
            if let Some((conversation, tools)) = self
                .entries
                .back()
                .and_then(|entry| entry.conversation.zip(entry.usage.tools.clone()))
            {
                self.conversations.note_tools(conversation, &tools);
            }
            while self.entries.len() > HISTORY_LIMIT {
                self.entries.pop_front();
            }
        }
    }
}

#[cfg(test)]
#[path = "tests/request_history.rs"]
mod tests;
