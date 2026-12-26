// SPDX-License-Identifier: MIT
use super::*;
use crate::test_support::FakeHost;

// As lsof gave them on the owner's machines: Splash's server on every
// address, OrbStack on loopback only, one socket on a LAN address.
const LSOF: &str = "p25511\ncpython3.13\nf8\nn*:8080\np21386\nf36\nn127.0.0.1:8000\nf93\nn[::1]:32222\nf40\nn192.168.50.132:9000\nf41\nn[::]:11434\n";

#[test]
fn lsof_gives_the_ports_reachable_on_loopback() {
    assert_eq!(parse_lsof(LSOF), vec![8080, 8000, 32222, 11434]);
}

#[test]
fn ss_gives_the_ports_of_the_runtime_s_processes_only() {
    let ss = "LISTEN 0 4096 127.0.0.1:8080 0.0.0.0:* users:((\"llama-server\",pid=123,fd=3))\n\
              LISTEN 0 128 0.0.0.0:22 0.0.0.0:* users:((\"sshd\",pid=9,fd=3))\n\
              LISTEN 0 4096 [::]:9931 [::]:* users:((\"llama-server\",pid=123,fd=4))\n\
              LISTEN 0 4096 10.0.0.5:7000 0.0.0.0:* users:((\"llama-server\",pid=123,fd=5))\n\
              LISTEN 0 4096 *:11434 *:* users:((\"ollama\",pid=1234,fd=6))\n";
    assert_eq!(parse_ss(ss, &[123]), vec![8080, 9931]);
    assert_eq!(parse_ss(ss, &[1234]), vec![11434]);
    assert_eq!(parse_ss(ss, &[12]), Vec::<u16>::new());
}

#[test]
fn ports_are_read_again_when_the_processes_change_or_ten_seconds_pass() {
    let host = FakeHost::default()
        .command(
            "/usr/sbin/lsof -nP -a -p 7,9 -iTCP -sTCP:LISTEN -Fn",
            "p7\nf3\nn*:8080\n",
        )
        .command(
            "/usr/sbin/lsof -nP -a -p 7,9 -iTCP -sTCP:LISTEN -Fn",
            "p7\nf3\nn*:9090\n",
        )
        .command(
            "/usr/sbin/lsof -nP -a -p 11 -iTCP -sTCP:LISTEN -Fn",
            "p11\nf3\nn127.0.0.1:1234\n",
        );
    let watched = host.clone();
    let mut listening = Listening::default();
    let start = Instant::now();
    assert_eq!(
        listening.update(&host, Platform::MacOs, &[9, 7], start),
        [8080]
    );
    // The same processes within ten seconds: no command.
    let calls = watched.calls().len();
    assert_eq!(
        listening.update(&host, Platform::MacOs, &[7, 9], start + REREAD / 2),
        [8080]
    );
    assert_eq!(watched.calls().len(), calls);
    // Ten seconds on, read again.
    assert_eq!(
        listening.update(&host, Platform::MacOs, &[7, 9], start + REREAD),
        [9090]
    );
    // Other processes: read at once.
    assert_eq!(
        listening.update(&host, Platform::MacOs, &[11], start + REREAD),
        [1234]
    );
    // No runtime: nothing listens, and nothing is asked.
    let calls = watched.calls().len();
    assert!(listening
        .update(&host, Platform::MacOs, &[], start + REREAD)
        .is_empty());
    assert_eq!(watched.calls().len(), calls);
}

/// A server on a port of its own: answers each request with `body` for the
/// path it names (404 for others), and returns the request lines it saw.
fn server(
    bodies: &'static [(&'static str, &'static str)],
) -> (u16, std::thread::JoinHandle<Vec<String>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let handle = std::thread::spawn(move || {
        let mut seen = Vec::new();
        let until = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < until {
            let Ok((mut stream, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut bytes = [0; 4096];
            let n = stream.read(&mut bytes).unwrap_or(0);
            let line = String::from_utf8_lossy(&bytes[..n])
                .lines()
                .next()
                .unwrap_or("")
                .to_owned();
            let path = line.split(' ').nth(1).unwrap_or("").to_owned();
            let reply = match bodies.iter().find(|(known, _)| *known == path) {
                Some((_, body)) => format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                ),
                None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
            };
            let _ = stream.write_all(reply.as_bytes());
            seen.push(line);
        }
        seen
    });
    (port, handle)
}

/// Ollama started with `OLLAMA_HOST=127.0.0.1:<port>`: not on 11434. The
/// collector reads where its process listens and asks there, through the
/// same path a live sample takes.
#[test]
fn a_runtime_on_a_port_of_its_own_is_asked_where_its_process_listens() {
    use crate::collector::Collector;
    let (port, served) = server(&[("/api/ps", r#"{"models":[]}"#)]);
    let ps = "  300 8388608 50.0 20.0 S 9 ollama /usr/local/bin/ollama serve\n";
    let lsof = format!("p300\nf3\nn127.0.0.1:{port}\n");
    let host = FakeHost::default()
        .command("/usr/sbin/sysctl -n hw.memsize", "38654705664\n")
        .command("/usr/sbin/sysctl -n hw.pagesize", "16384\n")
        .command(
            "/bin/ps -axo pid=,rss=,%cpu=,%mem=,state=,pagein=,comm=,args=",
            ps,
        )
        .command("/usr/sbin/lsof -nP -a -p 300 -iTCP -sTCP:LISTEN -Fn", &lsof);
    let mut collector = Collector::with_host(
        60,
        crate::test_support::offline_config(),
        Box::new(host),
        Platform::MacOs,
        None,
    );
    collector.llm_client.provider_adapter.port = None;
    let sample = collector.sample();
    assert!(
        sample.runtime.endpoint.ends_with(&format!(":{port}")),
        "{}",
        sample.runtime.endpoint
    );
    let seen = served.join().unwrap();
    assert!(
        seen.iter().any(|line| line.starts_with("GET /api/ps ")),
        "{seen:?}"
    );
}

/// A runtime listening on several ports (an admin port beside its API) is
/// asked on the one that answers.
#[test]
fn of_several_listening_ports_the_one_that_answers_is_asked() {
    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let (port, served) = server(&[("/api/ps", r#"{"models":[]}"#)]);
    let mut client =
        crate::omlx::LlmTelemetryClient::from_config(&crate::test_support::offline_config(), None);
    client.provider_adapter.port = None;
    let mut ports = vec![closed, port];
    ports.sort_unstable();
    client.set_listening(&ports);
    client.poll(Some("Ollama"));
    assert!(
        client.report().endpoint.ends_with(&format!(":{port}")),
        "{}",
        client.report().endpoint
    );
    let seen = served.join().unwrap();
    assert!(
        seen.iter().any(|line| line.starts_with("GET /api/ps ")),
        "{seen:?}"
    );
}

/// oMLX started with `--port` on a port no file names: its process says
/// where, and oMLX is asked there instead of at 8000.
#[test]
fn omlx_is_asked_where_its_process_listens_not_at_its_default() {
    let (port, served) = server(&[("/health", r#"{"status":"healthy"}"#)]);
    let config = crate::config::Config {
        baselines: Some(false),
        ..Default::default()
    };
    let mut client = crate::omlx::LlmTelemetryClient::from_config(&config, None);
    assert_ne!(client.port, port);
    client.set_listening(&[port]);
    client.poll(Some("oMLX"));
    assert_eq!(client.port, port);
    let seen = served.join().unwrap();
    assert!(
        seen.iter().any(|line| line.starts_with("GET /health ")),
        "{seen:?}"
    );
}

/// A port that takes the connection and never answers (an admin socket, a
/// hung worker) comes first: it may not use the whole poll, and the
/// runtime's real port after it is still found and kept.
#[test]
fn a_port_that_never_answers_does_not_hide_the_one_that_does() {
    let stalled = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let stalled_port = stalled.local_addr().unwrap().port();
    let (port, served) = server(&[("/api/ps", r#"{"models":[]}"#)]);
    let mut client =
        crate::omlx::LlmTelemetryClient::from_config(&crate::test_support::offline_config(), None);
    client.provider_adapter.port = None;
    let mut ports = vec![stalled_port, port];
    ports.sort_by_key(|p| *p != stalled_port);
    client.provider_adapter.set_listening(&ports);
    client.poll(Some("Ollama"));
    assert!(
        client.report().endpoint.ends_with(&format!(":{port}")),
        "{}",
        client.report().endpoint
    );
    drop(stalled);
    let seen = served.join().unwrap();
    assert!(
        seen.iter().any(|line| line.starts_with("GET /api/ps ")),
        "{seen:?}"
    );
}

#[test]
fn windows_and_minimal_linux_find_ports_owned_by_the_runtime() {
    let host = FakeHost::default()
        .command(
            "netstat.exe -ano",
            "TCP 0.0.0.0:9001 0.0.0.0:0 LISTENING 42\r\n\
            TCP [::1]:8080 [::]:0 ABHÖREN 42\r\n\
            TCP 127.0.0.1:8001 127.0.0.1:50000 ESTABLISHED 42\r\n\
            TCP 10.0.0.1:9999 0.0.0.0:0 LISTENING 42\r\n\
            TCP [::]:9090 [::]:0 LISTENING 142\r\n\
            UDP 127.0.0.1:53000 *:* 42\r\n",
        )
        .command(
            "netstat -ltnp",
            "tcp 0 0 0.0.0.0:9001 0.0.0.0:* LISTEN 42/server\n\
            tcp6 0 0 :::8080 :::* LISTEN 42/server\n\
            tcp 0 0 127.0.0.1:7700 0.0.0.0:* LISTEN -\n",
        );
    for platform in [Platform::Windows, Platform::Linux] {
        assert_eq!(read(&host, platform, &[42]), [8080, 9001]);
    }
}
