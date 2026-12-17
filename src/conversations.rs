// SPDX-License-Identifier: MIT
//! Client conversations, inferred: runtimes report requests, never the
//! conversation they belong to. A request continues the conversation whose last
//! prompt is the largest one not above it, among conversations active in the
//! last 10 minutes, provided its prompt is at most twice that prompt plus
//! 16,000 tokens; otherwise it starts a conversation of its own. A side call (a
//! conversation of one request under 2,000 tokens) is continued only by another
//! small request.
//!
//! An agent's conversation resends its whole context each turn, so its
//! prompts only grow, by an answer and a tool result at a time, never
//! fivefold; two conversations interleaved on one server stay two chains.
//! The bound keeps a one-off request (a test prompt at the model's full
//! context, a new conversation that opens large) from taking over a
//! conversation, whose own next request could then not join it. Checked on two
//! days of the owner's oMLX log (1,249 requests): the bound changes four
//! requests, all of that kind (815 → 39.8k, 1.1k → 20.2k, 1.4k → 44.9k and
//! 53.2k → 261.9k tokens), and breaks no chain.
//!
//! A context the client compacts, one that overtakes another conversation's, or
//! one that grows past the bound in a single turn can still start a new
//! conversation or join the wrong one: the rows are a reading, not the
//! runtime's record.
//!
//! The screen, the Journal and the JSON snapshot call a conversation a
//! session (`session A`, the sessions panel, `sessions[]`); the code calls
//! it a conversation so it is never taken for the run ([`crate::run`]).
use ratatui::style::Color;
use std::collections::VecDeque;
use std::time::{Duration, SystemTime};

/// Each conversation's colour, by letter order, wherever it is named: none of
/// them a grade (green, orange, red), the anomaly colour, or the prompt and
/// answer colours of the conversations' timelines.
pub(crate) const COLORS: [Color; 4] = [
    Color::Rgb(190, 155, 255),
    Color::Rgb(250, 145, 205),
    Color::Rgb(226, 198, 140),
    Color::Rgb(215, 225, 240),
];

/// The colour of the conversation lettered `letter`: `A` the first of `COLORS`,
/// and so on round them.
pub(crate) fn color(letter: &str) -> Color {
    let index = letter
        .bytes()
        .filter(u8::is_ascii_uppercase)
        .fold(0_usize, |n, b| n * 26 + usize::from(b - b'A') + 1)
        .saturating_sub(1);
    COLORS[index % COLORS.len()]
}

/// A conversation with no request for this long is over.
pub(crate) const IDLE: Duration = Duration::from_secs(10 * 60);

/// A one-request conversation with a smaller prompt is a side call (a title, a
/// summary) and shares the one-off calls' row until a second request gives
/// it a lane of its own.
pub(crate) const SMALL_PROMPT: u64 = 2_000;

/// A conversation's next prompt is at most this many times its last one,
/// plus `GROWTH_ALLOWANCE`: beyond that it is another conversation.
pub(crate) const GROWTH: u64 = 2;
/// Tokens a prompt may grow by whatever its size, so a conversation that
/// opened with a few hundred tokens can take its first tool result.
pub(crate) const GROWTH_ALLOWANCE: u64 = 16_000;

/// Whether a prompt of `prompt` tokens can continue a conversation whose
/// last prompt was `last`: no smaller, and within the growth bound.
pub(crate) fn continues(last: u64, prompt: u64) -> bool {
    last <= prompt && prompt <= last.saturating_mul(GROWTH).saturating_add(GROWTH_ALLOWANCE)
}

/// The most conversations kept; the oldest go first.
const KEPT: usize = 256;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Conversation {
    /// Stable for the run, in creation order.
    pub(crate) id: u64,
    /// `A`, `B`, … once it has a lane of its own; `None` while among the one-off calls.
    pub(crate) letter: Option<String>,
    /// The latest request's prompt: the context the conversation has now.
    pub(crate) last_prompt: u64,
    pub(crate) requests: u32,
    pub(crate) last_active: SystemTime,
    /// The tool set its latest request named, where the runtime's log gives
    /// one (`34·9569e382`): what tells an agent from its subagents.
    pub(crate) tools: Option<String>,
}

/// What a conversation is, by the tool set its client sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    /// The largest tool set in the window, or one near it: a coding agent.
    Agent,
    /// A tool set half the largest or smaller: what an agent starts for a
    /// task of its own (Claude Code's subagents send 8 tools against 34).
    Subagent,
    /// No tool set known: a chat, or a runtime whose log says nothing.
    Session,
}

impl Kind {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Subagent => "subagent",
            Self::Session => "session",
        }
    }
}

/// The kind of a conversation with `tools`, among conversations whose
/// largest tool set has `most` tools.
pub(crate) fn kind(tools: Option<&str>, most: Option<u32>) -> Kind {
    match (tools.and_then(crate::splash_log::tool_count), most) {
        (Some(count), Some(most)) if count.saturating_mul(2) <= most => Kind::Subagent,
        (Some(_), _) => Kind::Agent,
        (None, _) => Kind::Session,
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Tracker {
    pub(crate) conversations: VecDeque<Conversation>,
    next_id: u64,
    letters: usize,
}

/// `A`…`Z`, then `AA`, `AB`…: the letter for the `n`th conversation to get a lane.
pub(crate) fn letter(mut n: usize) -> String {
    let mut text = Vec::new();
    loop {
        text.push(b'A' + (n % 26) as u8);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    text.reverse();
    String::from_utf8(text).unwrap_or_default()
}

impl Tracker {
    /// The conversation a new request with `prompt` tokens joins at `at`, by the
    /// module's rule; a new conversation when none qualifies.
    pub(crate) fn join(&mut self, prompt: u64, at: SystemTime) -> u64 {
        let continued = self
            .conversations
            .iter()
            .enumerate()
            .filter(|(_, conversation)| {
                continues(conversation.last_prompt, prompt)
                    // A side call is no conversation for a large request to
                    // continue: only another small one joins it.
                    && (conversation.letter.is_some() || prompt < SMALL_PROMPT)
                    && at
                        .duration_since(conversation.last_active)
                        .map_or(true, |idle| idle < IDLE)
            })
            .max_by_key(|(_, conversation)| (conversation.last_prompt, conversation.id))
            .map(|(index, _)| index);
        let index = match continued {
            Some(index) => {
                let conversation = &mut self.conversations[index];
                conversation.last_prompt = prompt;
                conversation.requests = conversation.requests.saturating_add(1);
                conversation.last_active = conversation.last_active.max(at);
                index
            }
            None => {
                self.next_id += 1;
                self.conversations.push_back(Conversation {
                    id: self.next_id,
                    letter: None,
                    last_prompt: prompt,
                    requests: 1,
                    last_active: at,
                    tools: None,
                });
                if self.conversations.len() > KEPT {
                    self.conversations.pop_front();
                }
                self.conversations.len() - 1
            }
        };
        let conversation = &mut self.conversations[index];
        if conversation.letter.is_none() && (conversation.requests > 1 || prompt >= SMALL_PROMPT) {
            conversation.letter = Some(letter(self.letters));
            self.letters += 1;
        }
        conversation.id
    }

    /// A request of conversation `id` named its client's tool set.
    pub(crate) fn note_tools(&mut self, id: u64, tools: &str) {
        if let Some(conversation) = self.conversations.iter_mut().find(|c| c.id == id) {
            if conversation.tools.as_deref() != Some(tools) {
                conversation.tools = Some(tools.to_owned());
            }
        }
    }

    /// A request of conversation `id` was still in the server at `at`.
    pub(crate) fn touch(&mut self, id: u64, at: SystemTime) {
        if let Some(conversation) = self.conversations.iter_mut().find(|s| s.id == id) {
            conversation.last_active = conversation.last_active.max(at);
        }
    }

    /// Whether more than one conversation has had a lane of its own this run:
    /// only then do requests carry their conversation's letter (`A·16`), which
    /// with one conversation would say nothing.
    pub(crate) fn several(&self) -> bool {
        self.letters > 1
    }

    pub(crate) fn get(&self, id: u64) -> Option<&Conversation> {
        self.conversations
            .iter()
            .find(|conversation| conversation.id == id)
    }
}

/// How far back the sessions panel looks: as long as a conversation lasts idle.
pub(crate) const WINDOW: Duration = IDLE;

/// One request on a conversation's timeline: when it began and how long it spent
/// waiting, reading its prompt and writing its answer, in that order.
/// Waiting is the runtime's queue and the prompt phase while no token was
/// read; it is laid first, as it nearly always comes (a prompt that stalls
/// part-way is drawn the same way: the parts' sizes are exact, their order
/// is the usual one).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stretch {
    /// Its conversation; `None` until its size was known.
    pub(crate) conversation: Option<u64>,
    pub(crate) id: String,
    pub(crate) start: SystemTime,
    pub(crate) waiting: f64,
    pub(crate) prompt: f64,
    pub(crate) answer: f64,
    /// Still in the server at the latest sample.
    pub(crate) running: bool,
    /// Running, before its first token and not being read now: queued, or
    /// in its prompt phase with no token read for five seconds.
    pub(crate) waiting_now: bool,
    /// Running and reading its prompt, its first token held up long by the
    /// prompts read beside it: the seconds to its first token so far.
    pub(crate) held_back: Option<f64>,
}

impl Stretch {
    /// A request that ended at `end` (now, for one still running), its parts
    /// laid back from there: `start = end − total`.
    pub(crate) fn ending(
        conversation: Option<u64>,
        id: &str,
        end: SystemTime,
        timing: crate::request_history::Timing,
        running: bool,
    ) -> Self {
        let total = timing.total().max(0.0);
        Self {
            conversation,
            id: id.to_owned(),
            start: end
                .checked_sub(Duration::from_secs_f64(total))
                .unwrap_or(end),
            waiting: timing.waited().max(0.0),
            prompt: timing.prefill.max(0.0),
            answer: timing.decode.max(0.0),
            running,
            waiting_now: false,
            held_back: None,
        }
    }

    /// Time before its first token: waiting, then reading its prompt.
    pub(crate) fn first_token(&self) -> f64 {
        self.waiting + self.prompt
    }
}

/// The middle of `values`: the mean of the two middle ones for an even count.
pub(crate) fn median(values: &[f64]) -> Option<f64> {
    let mut sorted: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if sorted.is_empty() {
        return None;
    }
    sorted.sort_by(f64::total_cmp);
    let middle = sorted.len() / 2;
    Some(if sorted.len().is_multiple_of(2) {
        (sorted[middle - 1] + sorted[middle]) / 2.0
    } else {
        sorted[middle]
    })
}

#[cfg(test)]
#[path = "tests/conversations.rs"]
mod tests;
