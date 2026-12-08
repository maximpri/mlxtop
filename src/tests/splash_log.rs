// SPDX-License-Identifier: MIT
use super::*;
use std::io::Write;

// Lines as Splash 1.7.7 wrote them on the owner's server.
const AGENT: &str = "03:02:25 Done · request 1048 · input 165,156 · cached 164,288 · output 786 · tools 34·9569e382 · TTFT 1.3s · 42.2 tok/s · 3.1 tok/cycle";
const SUBAGENT: &str = "03:02:27 Done · request 1055 · input 10,939 · cached 9,472 · output 343 · tools 8·a77cb447 · TTFT 1.5s · 104.0 tok/s · 3.5 tok/cycle";
const SIDE_CALL: &str = "03:00:13 Done · request 1021 · input 791 · cached 0 · output 424 · TTFT 2.1s · 286.1 tok/s · 8.1 tok/cycle";
const STARTED: &str = "03:02:23 Started · request 1055 · input 10,939 · cached 9,472 · reuse ended: KV matched 288 tokens past the last state";

#[test]
fn a_done_line_gives_its_request_and_tool_set() {
    assert_eq!(
        parse_done(AGENT),
        Some(("1048".into(), Some("34·9569e382".into())))
    );
    assert_eq!(
        parse_done(SUBAGENT),
        Some(("1055".into(), Some("8·a77cb447".into())))
    );
    assert_eq!(parse_done(SIDE_CALL), Some(("1021".into(), None)));
    assert_eq!(parse_done(STARTED), None);
    assert_eq!(parse_done("21:14:30 Error · model_not_found"), None);
    assert_eq!(tool_count("34·9569e382"), Some(34));
    assert_eq!(tool_count("none"), None);
    // The cached prompt tokens, from a Done line only.
    assert_eq!(parse_cached(AGENT), Some(164_288));
    assert_eq!(parse_cached(SIDE_CALL), Some(0));
    assert_eq!(parse_cached(STARTED), None);
}

#[test]
fn the_log_is_read_a_tail_at_a_time() {
    let logs = std::env::temp_dir().join(format!("mlxtop-splash-log-{}", std::process::id()));
    let folder = logs.join("splash-coding");
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("splash.stdout.log");
    std::fs::write(&path, format!("{AGENT}\n{SIDE_CALL}\n")).unwrap();
    let mut log = ToolLog::in_folder(Some(logs.clone()));
    let now = Instant::now();
    log.read(now);
    assert_eq!(log.tools_of("1048"), Some("34·9569e382"));
    assert_eq!(log.tools_of("1021"), None);
    assert_eq!(log.tools_of("1055"), None);
    // Each finished request's cached count, which /status never gives.
    assert_eq!(log.cached_of("1048"), Some(164_288));
    assert_eq!(log.cached_of("1021"), Some(0));
    assert_eq!(log.cached_of("1055"), None);

    // A line half written is read once it is whole.
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    let (head, tail) = SUBAGENT.split_at(40);
    write!(file, "{STARTED}\n{head}").unwrap();
    log.read(now);
    assert_eq!(log.tools_of("1055"), None);
    writeln!(file, "{tail}").unwrap();
    log.read(now);
    assert_eq!(log.tools_of("1055"), Some("8·a77cb447"));

    // A log cut short is read again from its start.
    std::fs::write(&path, format!("{}\n", AGENT.replace("1048", "7"))).unwrap();
    log.read(now);
    assert_eq!(log.tools_of("7"), Some("34·9569e382"));
    std::fs::remove_dir_all(&logs).unwrap();
}

#[test]
fn no_log_folder_reads_nothing() {
    let mut log = ToolLog::in_folder(None);
    log.read(Instant::now());
    assert_eq!(log.tools_of("1"), None);
}
