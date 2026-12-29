// SPDX-License-Identifier: MIT
//! Content-free observations for the last completed proxy turn.
use crate::domain::Sample;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Turn {
    pub end: u64,
    pub duration: u64,
    pub local: bool,
    pub input: Option<u64>,
    pub growth: Option<i64>,
    pub uncached: Option<u64>,
    pub output: Option<u64>,
    pub reasoning: Option<u64>,
    pub first: Option<u64>,
    pub visible: Option<u64>,
    pub tool_ms: Option<u64>,
    pub tool_bytes: u64,
    pub schema_bytes: u64,
    pub messages: usize,
    pub tool_call: bool,
    pub tool_failed: bool,
    pub native_span: bool,
    pub missing: u64,
    pub completed: u64,
}

impl Turn {
    pub fn read(v: &Value, tool_ms: Option<u64>, local: bool) -> Self {
        let messages = v["messages"]
            .as_array()
            .or_else(|| v["input"].as_array())
            .map(Vec::as_slice)
            .unwrap_or_default();
        let tool_bytes = messages
            .iter()
            .filter(|m| m["role"] == "tool" || m["type"] == "function_call_output")
            .filter_map(|m| m["content"].as_str().or_else(|| m["output"].as_str()))
            .map(|s| s.len() as u64)
            .sum();
        let schema_bytes = v["tools"]
            .as_array()
            .filter(|a| !a.is_empty())
            .map_or(0, |a| {
                serde_json::to_vec(a).unwrap_or_default().len() as u64
            });
        Self {
            local,
            tool_ms,
            tool_bytes,
            schema_bytes,
            messages: messages.len(),
            ..Default::default()
        }
    }

    pub fn lines(&self, host: &str) -> Vec<String> {
        let show = |v: Option<u64>| v.map_or_else(|| "—".into(), |v| v.to_string());
        let growth = self
            .growth
            .map_or_else(String::new, |n| format!(" ({n:+})"));
        let delay = self
            .visible
            .zip(self.first)
            .map(|(v, f)| v.saturating_sub(f))
            .unwrap_or(0);
        let advice = if self.tool_failed {
            "Native tool failed. Check the tool result before retrying."
        } else if self.native_span && self.tool_ms.unwrap_or(0) > self.duration / 2 {
            "Tool events dominated the turn. Check argument and execution times."
        } else if self.tool_ms.unwrap_or(0) > self.duration {
            "Tool took longer than inference. Inspect tool execution."
        } else if delay >= 500 && self.reasoning.unwrap_or(0) > 0 {
            "Reasoning preceded visible output. Test a smaller reasoning budget."
        } else if self.uncached.unwrap_or(0) > 1024 && self.growth.is_some_and(|g| g > 0) {
            "Growing prompt with uncached work. Check the stable prefix."
        } else if self.tool_call {
            "Tool requested. Trace execution through the next tool result."
        } else if self.input.is_none() {
            "Missing usage. Exclude this turn from sizing."
        } else {
            "Compare queue, first output and host load in Inspect."
        };
        vec![
            format!(
                "Last turn {} ms · first {} · visible {} ms · tool {} ms",
                self.duration,
                show(self.first),
                show(self.visible),
                show(self.tool_ms)
            ),
            format!(
                "In {}{growth} · uncached {} · out {} · reasoning {}",
                show(self.input),
                show(self.uncached),
                show(self.output),
                show(self.reasoning)
            ),
            format!(
                "{} messages · tool results {} B · schemas {} B · missing {}/{}",
                self.messages, self.tool_bytes, self.schema_bytes, self.missing, self.completed
            ),
            host.into(),
            advice.into(),
        ]
    }
}

pub(crate) fn lines(s: &Sample, history: &crate::inspect::Timeline) -> Vec<String> {
    let Some(t) = &s.llm_extras.agent_turn else {
        return Vec::new();
    };
    let host = if !t.local || s.llm_remote {
        "Remote or unknown host · local sensors excluded".into()
    } else {
        crate::inspect::turn_host(history, t)
    };
    t.lines(&host)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn structure_is_content_free() {
        let mut t = Turn::read(
            &serde_json::json!({"messages":[{"role":"tool","content":"private"}],"tools":[{"name":"private"}]}),
            Some(1250),
            true,
        );
        assert_eq!(t.tool_bytes, 7);
        assert!(!serde_json::to_string(&t).unwrap().contains("private"));
        assert!(t.lines("").last().unwrap().contains("Tool took"));
        t.tool_ms = None;
        t.first = Some(10);
        t.visible = Some(1900);
        t.reasoning = Some(190);
        assert!(t.lines("").last().unwrap().contains("Reasoning"));
    }
}
