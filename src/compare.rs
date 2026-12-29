// SPDX-License-Identifier: MIT
//! Explicit loopback trials and opt-in local observations. No client text on disk.
use crate::advisor::EngineKind;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    hash::{Hash, Hasher},
    io::Write,
    path::PathBuf,
    sync::OnceLock,
    time::{Duration, Instant, SystemTime},
};

pub(crate) static LEARN: OnceLock<String> = OnceLock::new();
pub(crate) const HELP:&str="mlxtop compare [--workload FILE] ENGINE MODEL PORT@CONTEXTxSLOTS/KV PORT@CONTEXTxSLOTS/KV [up to four endpoints]\nExample: mlxtop compare ollama qwen3 11434@16384x2/int8 11435@32768x4/int8\nRun four synthetic checks per configured loopback server. Plan labels are supplied by you. No configuration changes.\nmlxtop proxy ENGINE --learn-plan CONTEXTxSLOTS/KV";

pub(crate) fn plan(s: &str) -> Option<String> {
    let (shape, kv) = s.split_once('/')?;
    let (c, n) = shape.split_once('x')?;
    let c = c.parse::<u64>().ok()?;
    let n = n.parse::<u8>().ok()?;
    if c == 0
        || n == 0
        || kv.is_empty()
        || kv.len() > 18
        || !kv
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" _-".contains(&b))
    {
        return None;
    }
    Some(format!("{c}x{n}/{}", kv.to_ascii_lowercase()))
}
pub(crate) fn identity(engine: EngineKind, model: &str) -> u64 {
    let mut hash = std::hash::DefaultHasher::new();
    (engine.canonical(), model).hash(&mut hash);
    hash.finish()
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ResultRow {
    key: u64,
    plan: String,
    session: u64,
    #[serde(default)]
    suite: u64,
    // None is the fixed benchmark. Live observations use a log2 prompt bucket.
    bucket: Option<u32>,
    ms: u64,
    ok: bool,
}
fn now() -> u64 {
    crate::proxy::unix_ms(SystemTime::now())
}
fn file() -> Option<PathBuf> {
    Some(crate::baseline_store::default_path()?.with_file_name("advisor-trials-v1.json"))
}
pub(crate) fn read() -> Vec<ResultRow> {
    let stamp = now();
    file()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|b| serde_json::from_slice::<Vec<ResultRow>>(&b).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|r| {
            r.session <= stamp
                && stamp.saturating_sub(r.session) <= 14 * 86400000
                && plan(&r.plan).is_some()
        })
        .collect()
}
pub(crate) fn append(mut rows: Vec<ResultRow>) -> std::io::Result<()> {
    use std::fs;
    if rows.is_empty() {
        return Ok(());
    }
    let path = file().ok_or_else(|| std::io::Error::other("no local state directory"))?;
    crate::baseline_store::private_folder(path.parent().unwrap())?;
    let temp = path.with_extension("lock");
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut f = opts.open(&temp)?;
    let result = (|| {
        let mut data = read();
        data.append(&mut rows);
        data.drain(..data.len().saturating_sub(2048));
        f.write_all(&serde_json::to_vec(&data)?)?;
        drop(f);
        fs::rename(&temp, &path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
pub(crate) fn observation(
    engine: &str,
    model: &str,
    session: u64,
    turn: &crate::agent_turn::Turn,
) -> Option<ResultRow> {
    let label = LEARN.get()?;
    if !turn.local || model.is_empty() {
        return None;
    }
    let p = turn.input?.max(1).ilog2();
    let ms = turn.visible?;
    Some(ResultRow {
        key: identity(EngineKind::from_provider(engine, None)?, model),
        plan: label.clone(),
        session,
        suite: 0,
        bucket: Some(p),
        ms,
        ok: !turn.tool_failed && turn.output.is_some_and(|n| n > 0),
    })
}
fn median(mut v: Vec<u64>) -> u64 {
    v.sort_unstable();
    if v.is_empty() {
        return 0;
    }
    let m = v.len() / 2;
    v[m].midpoint(v[(v.len() - 1) / 2])
}
#[derive(Clone, Debug, Default)]
pub(crate) struct Advice {
    pub winner: Option<String>,
    pub evidence: Vec<String>,
}
pub(crate) fn evaluate(data: &[ResultRow], key: u64, prompt: Option<u64>) -> Advice {
    let mut result = Advice::default();
    let suite = data
        .iter()
        .rev()
        .find(|r| r.key == key && r.bucket.is_none())
        .map_or(0, |r| r.suite);
    for bucket in std::iter::once(None).chain(prompt.map(|p| Some(p.max(1).ilog2()))) {
        let rows: Vec<_> = data
            .iter()
            .filter(|r| {
                r.key == key && r.bucket == bucket && (bucket.is_some() || r.suite == suite)
            })
            .collect();
        let mut scores = Vec::new();
        for name in rows
            .iter()
            .map(|r| &r.plan)
            .collect::<std::collections::BTreeSet<_>>()
        {
            let group: Vec<_> = rows.iter().filter(|r| &r.plan == name).collect();
            let sessions = group
                .iter()
                .map(|r| r.session)
                .collect::<std::collections::BTreeSet<_>>()
                .len();
            let good: Vec<_> = group.iter().filter(|r| r.ok).map(|r| r.ms).collect();
            if good.len() == group.len() && good.len() >= 4 && (bucket.is_none() || sessions >= 2) {
                scores.push((median(good), name.clone(), sessions, group.len()));
            }
        }
        scores.sort();
        if let [(a, name, sessions, n), (b, other, runs, count), ..] = scores.as_slice() {
            let lead = if bucket.is_some() {
                "Live first output"
            } else if suite != 0 {
                "Replay batch"
            } else {
                "Test wall time"
            };
            result.evidence.push(format!(
                "{lead} {name} {a} ms vs {other} {b} ms · n={n}/{count} runs={sessions}/{runs}"
            ));
            if *b > 0 && a.saturating_mul(100) < b.saturating_mul(95) {
                result.winner = Some(name.clone());
            }
        }
    }
    result
}
// Sample the lengths of complete active rosters, never messages from the file.
fn shapes(path: &str) -> Result<Vec<Vec<usize>>, Box<dyn std::error::Error>> {
    let file = std::io::BufReader::new(std::fs::File::open(path)?);
    let mut rows = Vec::new();
    let skipped = crate::recording::for_each_sample(file, |sample| {
        if crate::workload::Demand::of(&sample).is_none() {
            return;
        }
        let mut sizes: Vec<_> = sample
            .llm_requests
            .iter()
            .filter(|r| !r.completed && !r.queued)
            .map(|r| r.prompt.min(8192) as usize)
            .collect();
        sizes.sort_unstable_by(|a, b| b.cmp(a));
        sizes.truncate(4);
        if !sizes.is_empty() {
            rows.push(sizes)
        }
    })?;
    if rows.is_empty() || skipped > 0 {
        return Err("need a valid recording with complete local active requests".into());
    }
    rows.sort_by_key(|v| v.iter().sum::<usize>());
    Ok((0..4)
        .map(|i| rows[i * (rows.len() - 1) / 3].clone())
        .collect())
}
fn batch(port: u16, model: &str, round: usize, shape: &[usize]) -> (bool, u64) {
    let start = Instant::now();
    let ok = std::thread::scope(|scope| {
        let handles: Vec<_> = shape
            .iter()
            .enumerate()
            .map(|(i, &length)| scope.spawn(move || check(port, model, (round + i) % 4, length)))
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or(false))
            .collect::<Vec<_>>()
            .into_iter()
            .all(|ok| ok)
    });
    (ok, start.elapsed().as_millis() as u64)
}
fn check(port: u16, model: &str, round: usize, length: usize) -> bool {
    let (task, expected) = [
        ("17 + 25", "42"),
        ("9 times 8", "72"),
        ("81 divided by 3", "27"),
        ("107 minus 39", "68"),
    ][round];
    let padding = " data".repeat(length.saturating_sub(16));
    let prompt = format!("{padding}\nReply with only the decimal integer. Compute {task}.");
    let body=json!({"model":model,"messages":[{"role":"user","content":prompt}],"temperature":0,"stream":false,"max_tokens":128}).to_string();
    let reply = crate::http_client::pooled_agent()
        .post(format!("http://127.0.0.1:{port}/v1/chat/completions"))
        .config()
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .header("content-type", "application/json")
        .send(&body)
        .ok()
        .filter(|r| r.status().is_success())
        .and_then(|mut r| {
            r.body_mut()
                .with_config()
                .limit(1048576)
                .read_to_string()
                .ok()
        })
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
    reply.is_some_and(|r| {
        r["choices"][0]["message"]["content"]
            .as_str()
            .is_some_and(|s| s.trim() == expected)
    })
}
pub(crate) fn run(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    if args == ["--help"] {
        println!("{HELP}");
        return Ok(());
    }
    let (args, work, suite) = if args.first().is_some_and(|s| s == "--workload") {
        let work = shapes(args.get(1).ok_or(HELP)?)?;
        let mut hash = std::hash::DefaultHasher::new();
        work.hash(&mut hash);
        (&args[2..], work, hash.finish())
    } else {
        (args, vec![vec![0]; 4], 0)
    };
    if !(4..=6).contains(&args.len()) {
        return Err(HELP.into());
    }
    let engine = EngineKind::from_provider(&args[0], None).ok_or("unknown engine")?;
    let model = &args[1];
    if model.trim().is_empty() {
        return Err("missing model".into());
    }
    let mut arms = Vec::new();
    for s in &args[2..] {
        let (p, label) = s.split_once('@').ok_or(HELP)?;
        let port = p
            .parse::<u16>()
            .ok()
            .filter(|v| *v > 0)
            .ok_or("invalid port")?;
        let name = plan(label).ok_or(HELP)?;
        if arms.iter().any(|(n, l)| *n == port || *l == name) {
            return Err("use distinct endpoints and plans".into());
        }
        arms.push((port, name));
    }
    let key = identity(engine, model);
    let session = now();
    let mut rows = Vec::new();
    println!("Synthetic arithmetic · 4 tasks per declared plan · completion wall time");
    if suite != 0 {
        println!("Synthetic prompt targets · {work:?} · up to four parallel requests per batch");
    }
    for (round, shape) in work.iter().enumerate() {
        for (port, label) in &arms {
            let (ok, ms) = batch(*port, model, round, shape);
            println!(
                "{label} · task {} · {ms} ms · {}",
                round + 1,
                if ok { "pass" } else { "failed or unreachable" }
            );
            rows.push(ResultRow {
                key,
                session,
                suite,
                plan: label.clone(),
                bucket: None,
                ms,
                ok,
            });
        }
        arms.reverse();
    }
    let verdict = evaluate(&rows, key, None);
    for line in &verdict.evidence {
        println!("{line}")
    }
    if let Some(name) = verdict.winner {
        println!("Fastest passing plan · {name}")
    } else {
        println!("No decisive winner. Require two perfect plans and a gap above 5%.")
    }
    let failed = rows.iter().any(|r| !r.ok);
    append(rows)?;
    if failed {
        return Err("one or more checks failed. Review the declared endpoints and answers".into());
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rank_only_reliable_trials() {
        assert_eq!(plan("16384x4/Q4_0").unwrap(), "16384x4/q4_0");
        assert_eq!(plan("16384x0/K"), None);
        let mut rows = Vec::new();
        for i in 0..4 {
            for (ms, p) in [(200, "a"), (120, "b")] {
                rows.push(ResultRow {
                    key: 4,
                    session: i,
                    suite: 0,
                    plan: p.into(),
                    bucket: None,
                    ms,
                    ok: true,
                });
            }
        }
        assert_eq!(evaluate(&rows, 4, None).winner.as_deref(), Some("b"));
        rows[1].ok = false;
        assert!(evaluate(&rows, 4, None).winner.is_none());
        for r in &mut rows {
            r.ok = true;
            r.bucket = Some(10);
        }
        assert!(evaluate(&rows, 4, Some(512)).winner.is_none());
        assert_eq!(evaluate(&rows, 4, Some(1300)).winner.as_deref(), Some("b"));
    }
}
#[cfg(test)]
#[test]
fn recording_shapes_bound_parallel_load() {
    let work = shapes(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/tests/fixtures/splash_five_sessions_2026-12-07.rec"
    ))
    .unwrap();
    assert_eq!(work.len(), 4);
    assert!(work
        .iter()
        .all(|batch| batch.len() <= 4 && batch.iter().all(|n| *n <= 8192)));
    assert_eq!(work.last().unwrap().len(), 4);
}
