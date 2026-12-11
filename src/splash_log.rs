// SPDX-License-Identifier: MIT
//! The tool set of each finished Splash request, read from Splash's own log.
//!
//! Splash's `/status` lists a request's id, size and phase, never who sent
//! it. Its log writes a line for each request as it ends:
//!
//! `03:02:25 Done · request 1048 · input 165,156 · cached 164,288 · output 786 ·
//! tools 34·9569e382 · TTFT 1.3s · 42.2 tok/s`
//!
//! `tools 34·9569e382` is the client's tool set: how many tools, and a
//! fingerprint of them. An agent and the subagents it starts send different
//! sets (on the owner's server, 34 tools for the agent and 8 for each
//! subagent), and a title or summary call sends none. That is what the
//! sessions panel needs to say which session is the agent.
//!
//! Only the log of a server on this machine is read, a tail at a time: the
//! newest `splash.stdout.log` under `~/Library/Logs/splash-*`. Nothing else
//! of the log is kept.
use std::collections::VecDeque;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How much of an existing log is read when it is first found: enough for
/// the requests of the last minutes.
const FIRST_READ: u64 = 512 * 1024;
/// The most read in one poll.
const MOST_PER_POLL: u64 = 1024 * 1024;
/// Requests whose tool set is kept, the newest last.
const KEPT: usize = 2048;
/// How often the log directories are searched again for a newer log.
const RESCAN: Duration = Duration::from_secs(30);

/// `(request id, tool set)` of a `Done` line; the tool set is `None` for a
/// request that sent no tools.
pub(crate) fn parse_done(line: &str) -> Option<(String, Option<String>)> {
    let rest = &line[line.find(" Done · request ")? + " Done · request ".len()..];
    let id: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if id.is_empty() {
        return None;
    }
    let tools = rest.split(" · ").find_map(|part| {
        let set = part.strip_prefix("tools ")?.trim();
        let (count, fingerprint) = set.split_once('·')?;
        (count.chars().all(|c| c.is_ascii_digit())
            && !count.is_empty()
            && !fingerprint.is_empty()
            && fingerprint.chars().all(|c| c.is_ascii_alphanumeric()))
        .then(|| set.to_owned())
    });
    Some((id, tools))
}

/// The cached prompt tokens a `Done` line gives (`cached 164,288`): the
/// count Splash's `/status` never says per request. With several prompts
/// read at once, its totals cannot tell them apart; this line can.
pub(crate) fn parse_cached(line: &str) -> Option<u64> {
    let rest = &line[line.find(" Done · request ")?..];
    rest.split(" · ").find_map(|part| {
        let digits = part.strip_prefix("cached ")?.trim().replace(',', "");
        (!digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
            .then(|| digits.parse().ok())
            .flatten()
    })
}

/// How many tools a set `34·9569e382` holds.
pub(crate) fn tool_count(tools: &str) -> Option<u32> {
    tools.split_once('·')?.0.parse().ok()
}

/// The newest `splash.stdout.log` in the `splash-*` folders of `logs`.
fn newest_log(logs: &Path) -> Option<PathBuf> {
    std::fs::read_dir(logs)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("splash"))
        .map(|entry| entry.path().join("splash.stdout.log"))
        .filter_map(|path| Some((path.metadata().ok()?.modified().ok()?, path)))
        .max_by_key(|(modified, _)| *modified)
        .map(|(_, path)| path)
}

#[derive(Debug, Default)]
pub(crate) struct ToolLog {
    /// The folder the `splash-*` log folders are in.
    logs: Option<PathBuf>,
    path: Option<PathBuf>,
    /// Where the next read starts: after the last whole line read.
    offset: u64,
    searched_at: Option<Instant>,
    /// Each finished request's tool set and cached prompt tokens.
    tools: VecDeque<(String, Option<String>, Option<u64>)>,
}

impl ToolLog {
    /// A reader of the Splash logs under `logs` (`~/Library/Logs`).
    pub(crate) fn in_folder(logs: Option<PathBuf>) -> Self {
        Self {
            logs,
            ..Self::default()
        }
    }

    /// Reads what the log gained since the last call.
    pub(crate) fn read(&mut self, now: Instant) {
        let due = self
            .searched_at
            .is_none_or(|at| now.duration_since(at) >= RESCAN);
        if due {
            self.searched_at = Some(now);
            let newest = self.logs.as_deref().and_then(newest_log);
            if newest != self.path {
                self.path = newest;
                self.offset = u64::MAX;
            }
        }
        let Some(path) = self.path.clone() else {
            return;
        };
        let Ok(mut file) = File::open(&path) else {
            return;
        };
        let Ok(len) = file.metadata().map(|metadata| metadata.len()) else {
            return;
        };
        let first = self.offset == u64::MAX;
        if first {
            self.offset = len.saturating_sub(FIRST_READ);
        } else if len < self.offset {
            // Rotated or cut short: start again from its beginning.
            self.offset = 0;
        }
        let want = (len - self.offset).min(MOST_PER_POLL);
        if want == 0 || file.seek(SeekFrom::Start(self.offset)).is_err() {
            return;
        }
        let mut bytes = Vec::with_capacity(want as usize);
        if file.take(want).read_to_end(&mut bytes).is_err() {
            return;
        }
        // Only whole lines; a first read past the start skips the partial one.
        let Some(end) = bytes.iter().rposition(|b| *b == b'\n') else {
            return;
        };
        let start = if first && self.offset > 0 {
            bytes
                .iter()
                .position(|b| *b == b'\n')
                .map_or(end, |at| at + 1)
        } else {
            0
        };
        self.offset += end as u64 + 1;
        for line in String::from_utf8_lossy(&bytes[start..=end]).lines() {
            if let Some((id, tools)) = parse_done(line) {
                self.remember(id, tools, parse_cached(line));
            }
        }
    }

    fn remember(&mut self, id: String, tools: Option<String>, cached: Option<u64>) {
        self.tools.retain(|(known, ..)| *known != id);
        self.tools.push_back((id, tools, cached));
        while self.tools.len() > KEPT {
            self.tools.pop_front();
        }
    }

    /// The tool set the log gave request `id`, once it has ended.
    pub(crate) fn tools_of(&self, id: &str) -> Option<&str> {
        self.tools
            .iter()
            .rev()
            .find(|(known, ..)| known == id)
            .and_then(|(_, tools, _)| tools.as_deref())
    }

    /// The cached prompt tokens the log gave request `id`, once it has ended.
    pub(crate) fn cached_of(&self, id: &str) -> Option<u64> {
        self.tools
            .iter()
            .rev()
            .find(|(known, ..)| known == id)
            .and_then(|(.., cached)| *cached)
    }
}

#[cfg(test)]
#[path = "tests/splash_log.rs"]
mod tests;
