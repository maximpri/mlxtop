// SPDX-License-Identifier: MIT
//! Client sessions, inferred: runtimes report requests, never the
//! conversation they belong to. A request joins the session whose context it
//! continues: among sessions active in the last 10 minutes whose last prompt
//! is no larger than this one, the one with the largest last prompt; with
//! none, it starts a new session. A side call (a session of one request
//! under 2,000 tokens) is continued only by another small request.
//!
//! An agent's conversation resends its whole context each turn, so its
//! prompts only grow; two conversations interleaved on one server stay two
//! chains. A context the client compacts, or one that overtakes another
//! session's, can start a new session or join the wrong one: the lanes are
//! a reading, not the runtime's record.
use std::collections::VecDeque;
use std::time::{Duration, SystemTime};

/// A session with no request for this long is over.
pub(crate) const IDLE: Duration = Duration::from_secs(10 * 60);

/// A one-request session with a smaller prompt is a side call (a title, a
/// summary) and shares the `other` lane until a second request makes it a
/// conversation.
pub(crate) const SMALL_PROMPT: u64 = 2_000;

/// The most sessions kept; the oldest go first.
const KEPT: usize = 256;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Session {
    /// Stable for the run, in creation order.
    pub(crate) id: u64,
    /// `A`, `B`, … once it has a lane of its own; `None` while in `other`.
    pub(crate) letter: Option<String>,
    /// The latest request's prompt: the context the conversation has now.
    pub(crate) last_prompt: u64,
    pub(crate) requests: u32,
    pub(crate) last_active: SystemTime,
}

/// The lane a session is drawn in.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Lane {
    Own(String),
    Other,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Tracker {
    pub(crate) sessions: VecDeque<Session>,
    next_id: u64,
    letters: usize,
}

/// `A`…`Z`, then `AA`, `AB`…: the letter for the `n`th session to get a lane.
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
    /// The session a new request with `prompt` tokens joins at `at`, by the
    /// module's rule; a new session when none qualifies.
    pub(crate) fn join(&mut self, prompt: u64, at: SystemTime) -> u64 {
        let continued = self
            .sessions
            .iter()
            .enumerate()
            .filter(|(_, session)| {
                session.last_prompt <= prompt
                    // A side call is no conversation for a large request to
                    // continue: only another small one joins it.
                    && (session.letter.is_some() || prompt < SMALL_PROMPT)
                    && at
                        .duration_since(session.last_active)
                        .map_or(true, |idle| idle < IDLE)
            })
            .max_by_key(|(_, session)| (session.last_prompt, session.id))
            .map(|(index, _)| index);
        let index = match continued {
            Some(index) => {
                let session = &mut self.sessions[index];
                session.last_prompt = prompt;
                session.requests = session.requests.saturating_add(1);
                session.last_active = session.last_active.max(at);
                index
            }
            None => {
                self.next_id += 1;
                self.sessions.push_back(Session {
                    id: self.next_id,
                    letter: None,
                    last_prompt: prompt,
                    requests: 1,
                    last_active: at,
                });
                if self.sessions.len() > KEPT {
                    self.sessions.pop_front();
                }
                self.sessions.len() - 1
            }
        };
        let session = &mut self.sessions[index];
        if session.letter.is_none() && (session.requests > 1 || prompt >= SMALL_PROMPT) {
            session.letter = Some(letter(self.letters));
            self.letters += 1;
        }
        session.id
    }

    /// A request of session `id` was still in the server at `at`.
    pub(crate) fn touch(&mut self, id: u64, at: SystemTime) {
        if let Some(session) = self.sessions.iter_mut().find(|s| s.id == id) {
            session.last_active = session.last_active.max(at);
        }
    }

    pub(crate) fn get(&self, id: u64) -> Option<&Session> {
        self.sessions.iter().find(|session| session.id == id)
    }

    /// The lane session `id` is drawn in; an unknown session is `other`.
    pub(crate) fn lane(&self, id: Option<u64>) -> Lane {
        id.and_then(|id| self.get(id))
            .and_then(|session| session.letter.clone())
            .map_or(Lane::Other, Lane::Own)
    }
}

#[cfg(test)]
#[path = "tests/sessions.rs"]
mod tests;
