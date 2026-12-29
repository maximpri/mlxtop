// SPDX-License-Identifier: MIT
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
