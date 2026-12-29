// SPDX-License-Identifier: MIT
use super::*;
use crate::cli::{parse_args, CliAction};
use crate::config::Config;
use std::io::Cursor;
use std::sync::mpsc;

const WAIT: Duration = Duration::from_secs(10);

type Script = Box<dyn FnOnce(TcpStream) + Send>;

/// A stand-in engine on an ephemeral loopback port: each connection's
/// request is sent to `requests`, then the next script answers it.
struct Engine {
    port: u16,
    requests: mpsc::Receiver<(Head, Vec<u8>)>,
}

fn engine(scripts: Vec<Script>) -> Engine {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (send, requests) = mpsc::channel();
    thread::spawn(move || {
        for script in scripts {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let _ = stream.set_read_timeout(Some(WAIT));
            let mut held = Vec::new();
            let Ok(head) = read_head(&mut &stream, &mut held, || false) else {
                continue;
            };
            let framing = Framing::of(&head, Framing::Length(0));
            let mut reader = Body {
                source: &stream,
                held,
                framing,
            };
            let mut body = Vec::new();
            while let Ok(Some(piece)) = reader.next() {
                body.extend(piece);
            }
            let _ = send.send((head, body));
            script(stream);
        }
    });
    Engine { port, requests }
}

fn answer(text: impl Into<String>) -> Script {
    let text = text.into();
    Box::new(move |mut stream| {
        let _ = stream.write_all(text.as_bytes());
    })
}

fn chunk(text: &str) -> String {
    format!("{:x}\r\n{text}\r\n", text.len())
}

struct Proxy {
    address: SocketAddr,
    state: PathBuf,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Proxy {
    fn state(&self) -> State {
        State::read(&self.state).unwrap_or_default()
    }

    /// The state once `ready` holds of it.
    fn state_when(&self, ready: impl Fn(&State) -> bool) -> State {
        let deadline = Instant::now() + WAIT;
        loop {
            let state = self.state();
            if ready(&state) {
                return state;
            }
            assert!(Instant::now() < deadline, "state never came: {state:?}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Sends `request` and returns everything that comes back.
    fn ask(&self, request: &str) -> String {
        let mut stream = TcpStream::connect(self.address).unwrap();
        stream.set_read_timeout(Some(WAIT)).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut reply = Vec::new();
        let _ = stream.read_to_end(&mut reply);
        String::from_utf8_lossy(&reply).into_owned()
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = std::fs::remove_dir_all(self.state.parent().unwrap());
    }
}

fn proxy(label: &str, port: u16) -> Proxy {
    let folder = std::env::temp_dir().join(format!("mlxtop-proxy-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let state = State::path_in(&folder, "mlx-lm");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let target = Target {
        host: "127.0.0.1".into(),
        port,
    };
    let thread = {
        let (stop, state) = (Arc::clone(&stop), state.clone());
        thread::spawn(move || {
            run("mlx-lm", listener, target, Some(state), &|| {
                stop.load(Ordering::SeqCst)
            })
            .unwrap();
        })
    };
    Proxy {
        address,
        state,
        stop,
        thread: Some(thread),
    }
}

fn post(path: &str, extra: &str, body: &str) -> String {
    format!(
        "POST {path} HTTP/1.1\r\nHost: localhost:1\r\n{extra}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

/// A reply's head and its body with chunked encoding taken off.
fn parts(reply: &str) -> (Head, String) {
    let mut held = reply.as_bytes().to_vec();
    let head = read_head(&mut Cursor::new(Vec::new()), &mut held, || false).unwrap();
    let framing = Framing::of(&head, Framing::Close);
    let mut reader = Body {
        source: Cursor::new(Vec::new()),
        held,
        framing,
    };
    let mut body = Vec::new();
    while let Ok(Some(piece)) = reader.next() {
        body.extend(piece);
    }
    (head, String::from_utf8(body).unwrap())
}

const CHAT: &str =
    r#"{"model":"qwen-test","stream":true,"messages":[{"role":"user","content":"hi"}]}"#;

fn delta(text: &str) -> String {
    format!(
        "data: {}\n\n",
        json!({"choices":[{"delta":{"content":text}}]})
    )
}

#[test]
fn a_streamed_chat_is_forwarded_counted_as_it_runs_and_recorded_when_it_ends() {
    let (go, wait) = mpsc::channel::<()>();
    let usage = format!(
        "data: {}\n\n",
        json!({"choices":[],"usage":{"prompt_tokens":900,"completion_tokens":4,
            "prompt_tokens_details":{"cached_tokens":800}}})
    );
    let engine = engine(vec![Box::new(move |mut stream| {
        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nX-Engine: yes\r\nTransfer-Encoding: chunked\r\n\r\n";
        let begin = format!("{head}{}{}", chunk(&delta("a")), chunk(&delta("b")));
        stream.write_all(begin.as_bytes()).unwrap();
        wait.recv_timeout(WAIT).unwrap();
        let rest = format!(
            "{}{}{}0\r\n\r\n",
            chunk(&format!("{}{}", delta("c"), delta("d"))),
            chunk(&usage),
            chunk("data: [DONE]\n\n")
        );
        stream.write_all(rest.as_bytes()).unwrap();
    })]);
    let proxy = Arc::new(proxy("stream", engine.port));
    let client = {
        let proxy = Arc::clone(&proxy);
        thread::spawn(move || {
            proxy.ask(&post(
                "/v1/chat/completions",
                "Authorization: Bearer k\r\nAccept-Encoding: gzip\r\nConnection: keep-alive\r\n",
                CHAT,
            ))
        })
    };

    // While it runs, the state names it with what has streamed.
    let running = proxy.state_when(|state| state.active.iter().any(|a| a.pieces == 2));
    assert_eq!(running.provider, "mlx-lm");
    assert_eq!(running.listen, proxy.address.to_string());
    assert_eq!(running.to, format!("127.0.0.1:{}", engine.port));
    let [active] = running.active.as_slice() else {
        panic!("one request runs: {running:?}");
    };
    assert_eq!(active.model.as_deref(), Some("qwen-test"));
    assert!(active.id.starts_with("proxy-") && active.id.ends_with("-1"));
    assert!(active.first_token_ms.is_some() && active.quiet_ms.is_some());
    assert_eq!(running.running(running.written_ms).len(), 1);
    assert!(running.finished.is_empty());

    go.send(()).unwrap();
    let (head, body) = parts(&client.join().unwrap());
    assert_eq!(head.line, "HTTP/1.1 200 OK");
    assert_eq!(head.get("x-engine"), Some("yes"));
    assert_eq!(head.get("transfer-encoding"), Some("chunked"));
    assert_eq!(head.get("connection"), Some("close"));
    // The client's stream, without the usage chunk only the proxy asked for.
    assert_eq!(
        body,
        format!(
            "{}{}{}{}data: [DONE]\n\n",
            delta("a"),
            delta("b"),
            delta("c"),
            delta("d")
        )
    );

    // The engine got the client's request, to its own name, with usage asked.
    let (sent, sent_body) = engine.requests.recv_timeout(WAIT).unwrap();
    assert_eq!(sent.line, "POST /v1/chat/completions HTTP/1.1");
    assert_eq!(sent.get("host"), Some(running.to.as_str()));
    assert_eq!(sent.get("authorization"), Some("Bearer k"));
    assert_eq!(sent.get("connection"), Some("close"));
    assert_eq!(sent.get("accept-encoding"), Some("identity"));
    assert_eq!(
        String::from_utf8(sent_body).unwrap(),
        CHAT.replacen('{', r#"{"stream_options":{"include_usage":true},"#, 1)
    );

    let done = proxy.state_when(|state| state.active.is_empty() && !state.finished.is_empty());
    let [record] = done.finished.as_slice() else {
        panic!("one request finished: {done:?}");
    };
    assert_eq!(record["provider"], "mlx-lm");
    assert_eq!(record["model"], "qwen-test");
    assert_eq!(record["request_id"], json!(active.id));
    assert_eq!(
        record["usage"],
        json!({"prompt_tokens":900,"completion_tokens":4,
            "prompt_tokens_details":{"cached_tokens":800}})
    );
    assert!(record["timings"]["time_to_first_token_ms"].is_u64());
}

#[test]
fn an_engine_that_refuses_the_added_field_is_asked_again_as_the_client_asked() {
    let ok = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n{}",
        delta("a")
    );
    let engine = engine(vec![
        answer("HTTP/1.1 400 Bad Request\r\nContent-Length: 2\r\n\r\nno"),
        answer(ok.clone()),
        answer(ok.clone()),
    ]);
    let proxy = proxy("refused", engine.port);
    let request = post("/v1/chat/completions", "", CHAT);
    let (head, body) = parts(&proxy.ask(&request));
    assert_eq!((head.line.as_str(), body), ("HTTP/1.1 200 OK", delta("a")));
    let bodies: Vec<String> = (0..2)
        .map(|_| String::from_utf8(engine.requests.recv_timeout(WAIT).unwrap().1).unwrap())
        .collect();
    assert!(bodies[0].contains("stream_options"));
    assert_eq!(bodies[1], CHAT);
    // And nothing is added from then on.
    proxy.ask(&request);
    assert_eq!(
        engine.requests.recv_timeout(WAIT).unwrap().1,
        CHAT.as_bytes()
    );
    // The engine never said how long the prompts were: nothing to record.
    let state = proxy.state_when(|state| state.active.is_empty());
    assert!(state.finished.is_empty());
}

#[test]
fn what_is_not_a_completion_passes_through_as_it_is() {
    let engine = engine(vec![
        answer("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: keep-alive\r\n\r\n{\"data\":[]}"),
        // No length and no chunks: the body ends with the connection.
        answer("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nuntil close"),
        answer("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nuntil close"),
        answer("HTTP/1.1 204 No Content\r\n\r\n"),
        answer("HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"),
    ]);
    let proxy = proxy("plain", engine.port);
    let reply =
        proxy.ask("GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1:9\r\nAccept-Encoding: gzip\r\n\r\n");
    let (head, body) = parts(&reply);
    assert_eq!(head.get("content-length"), Some("11"));
    assert_eq!(head.get("connection"), Some("close"));
    assert_eq!(body, "{\"data\":[]}");
    let (sent, sent_body) = engine.requests.recv_timeout(WAIT).unwrap();
    assert_eq!(sent.line, "GET /v1/models HTTP/1.1");
    // Only a measured answer has to be readable.
    assert_eq!(sent.get("accept-encoding"), Some("gzip"));
    assert_eq!(sent.get("content-length"), None);
    assert!(sent_body.is_empty());

    let (head, body) = parts(&proxy.ask("GET /a HTTP/1.1\r\nHost: [::1]:8\r\n\r\n"));
    assert_eq!(head.get("transfer-encoding"), Some("chunked"));
    assert_eq!(body, "until close");
    // A client that cannot read chunks gets the body until the close.
    let reply = proxy.ask("GET /a HTTP/1.0\r\nHost: localhost\r\n\r\n");
    assert!(reply.ends_with("\r\n\r\nuntil close") && !reply.contains("chunked"));
    let reply = proxy.ask("DELETE /a HTTP/1.1\r\nHost: localhost\r\n\r\n");
    assert!(reply.starts_with("HTTP/1.1 204 No Content\r\n") && reply.ends_with("\r\n\r\n"));
    assert!(reply.contains("Content-Length: 0\r\n"));
    // An interim answer is not the answer.
    let (head, body) = parts(&proxy.ask("GET /a HTTP/1.1\r\nHost: localhost\r\n\r\n"));
    assert_eq!(
        (head.line.as_str(), body.as_str()),
        ("HTTP/1.1 200 OK", "ok")
    );
    assert!(proxy.state().finished.is_empty());
}

#[test]
fn a_whole_answer_is_recorded_with_the_engines_own_counts() {
    let document = json!({"model":"served","choices":[{"message":{"content":"hello"}}],
        "usage":{"prompt_tokens":120,"completion_tokens":30},
        "timings":{"cache_n":100,"predicted_per_second":44.0,"prompt_per_second":800.0}})
    .to_string();
    let ollama = json!({"model":"llama3","done":true,"message":{"content":"x"},
        "prompt_eval_count":10,"eval_count":5,"eval_duration":500_000_000u64,
        "load_duration":2_000_000_000u64})
    .to_string();
    let gzip = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\nContent-Length: 3\r\n\r\n\x1f\x08\x00";
    let engine = engine(vec![
        answer(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{document}",
            document.len()
        )),
        answer(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{ollama}",
            ollama.len()
        )),
        answer("HTTP/1.1 500 Internal Server Error\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}"),
        answer(gzip),
    ]);
    let proxy = proxy("whole", engine.port);
    let request = post(
        "/v1/chat/completions",
        "",
        r#"{"model":"asked","messages":[]}"#,
    );
    let (head, body) = parts(&proxy.ask(&request));
    assert_eq!(
        head.get("content-length"),
        Some(document.len().to_string().as_str())
    );
    assert_eq!(body, document);
    // Not a stream: sent on byte for byte.
    assert_eq!(
        engine.requests.recv_timeout(WAIT).unwrap().1,
        br#"{"model":"asked","messages":[]}"#
    );
    // A chunked request body reaches the engine with its length.
    let chunked = format!(
        "POST /api/chat HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\n\r\n{}0\r\n\r\n",
        chunk(r#"{"model":"llama3","stream":false}"#)
    );
    assert_eq!(parts(&proxy.ask(&chunked)).1, ollama);
    let (sent, sent_body) = engine.requests.recv_timeout(WAIT).unwrap();
    assert_eq!(sent.get("content-length"), Some("33"));
    assert_eq!(sent.get("transfer-encoding"), None);
    assert_eq!(sent_body, br#"{"model":"llama3","stream":false}"#);
    // A failure and an answer that cannot be read pass and are not recorded.
    assert!(proxy.ask(&request).starts_with("HTTP/1.1 500 "));
    assert!(proxy.ask(&request).ends_with("\x1f\x08\x00"));

    let state = proxy.state_when(|state| state.active.is_empty() && state.finished.len() == 2);
    // Named as the client asked, whatever the engine calls what it serves.
    assert_eq!(state.finished[0]["model"], "asked");
    assert_eq!(state.prompt_tokens_total, Some(120));
    assert_eq!(state.cached_tokens_total, Some(100));
    assert_eq!(
        state.finished[0]["usage"],
        json!({"prompt_tokens":120,"completion_tokens":30,
            "prompt_tokens_details":{"cached_tokens":100}})
    );
    assert_eq!(
        state.finished[0]["timings"],
        json!({"output_tokens_per_second":44.0,"prompt_tokens_per_second":800.0})
    );
    assert_eq!(state.finished[1]["model"], "llama3");
    assert_eq!(
        state.finished[1]["timings"],
        json!({"output_tokens_per_second":10.0,"model_load_ms":2000})
    );
}

#[test]
fn a_proxy_that_stops_says_so_and_lets_go_of_its_port() {
    let free = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut proxy = proxy("stopping", free);
    let started = proxy.state_when(|state| !state.listen.is_empty());
    assert!(!started.stopped && started.alive(started.written_ms));
    proxy.stop.store(true, Ordering::SeqCst);
    proxy.thread.take().unwrap().join().unwrap();
    let stopped = proxy.state();
    assert!(stopped.stopped && stopped.active.is_empty());
    assert!(!stopped.alive(stopped.written_ms));
    assert!(TcpStream::connect(proxy.address).is_err());
}

#[test]
fn the_proxy_answers_for_itself_when_it_cannot_forward() {
    // A port nothing listens on: bound, then let go.
    let free = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let proxy = proxy("refusals", free);
    let reply = proxy.ask(&post("/v1/chat/completions", "", CHAT));
    assert!(reply.starts_with("HTTP/1.1 502 Bad Gateway\r\n"), "{reply}");
    assert!(reply.contains(&format!(
        "mlxtop proxy: nothing answers at http://127.0.0.1:{free}"
    )));
    assert!(proxy
        .state_when(|state| state.active.is_empty())
        .finished
        .is_empty());
    // A page whose name a DNS server pointed here is not forwarded.
    let reply = proxy.ask("GET /v1/models HTTP/1.1\r\nHost: evil.example\r\n\r\n");
    assert!(reply.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{reply}");
    assert!(proxy
        .ask("GET /v1/models HTTP/1.1\r\n\r\n")
        .starts_with("HTTP/1.1 403 "));
    assert!(proxy
        .ask("nonsense\r\nHost: localhost\r\n\r\n")
        .starts_with("HTTP/1.1 400 "));
    assert_eq!(proxy.ask("\r\n\r\n"), "");
    let reply = proxy.ask(&format!(
        "POST /a HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n",
        BODY_LIMIT + 1
    ));
    assert!(reply.starts_with("HTTP/1.1 413 "), "{reply}");
    let reply = proxy.ask("GET /ws HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\n\r\n");
    assert!(reply.starts_with("HTTP/1.1 502 "), "{reply}");
}

#[test]
fn a_client_that_hangs_up_takes_its_request_off_the_engine() {
    let (send, closed) = mpsc::channel();
    let engine = engine(vec![Box::new(move |mut stream| {
        // The engine is still reading the prompt: it has sent nothing.
        let mut byte = [0u8; 1];
        let _ = send.send(matches!(stream.read(&mut byte), Ok(0)));
    })]);
    let proxy = proxy("hangup", engine.port);
    let mut client = TcpStream::connect(proxy.address).unwrap();
    client
        .write_all(post("/v1/chat/completions", "", CHAT).as_bytes())
        .unwrap();
    proxy.state_when(|state| state.active.len() == 1);
    drop(client);
    assert!(
        closed.recv_timeout(WAIT).unwrap(),
        "the engine saw the close"
    );
    let hangup_state = proxy.state_when(|state| state.active.is_empty());
    assert!(hangup_state.finished.is_empty());
    assert_eq!(hangup_state.aborts_total, 1);
    assert_eq!(hangup_state.errors_total, 0);
}

#[test]
fn proxy_tallies_upstream_4xx_5xx_and_truncated_length_completions() {
    let truncated_body = json!({
        "model": "qwen-think",
        "choices": [{"message": {"content": "partial"}, "finish_reason": "length"}],
        "usage": {
            "prompt_tokens": 200,
            "completion_tokens": 128,
            "completion_tokens_details": {"reasoning_tokens": 96}
        }
    })
    .to_string();
    let engine = engine(vec![
        answer("HTTP/1.1 429 Too Many Requests\r\nContent-Length: 4\r\n\r\nbusy"),
        answer("HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\n\r\ndown"),
        answer(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{truncated_body}",
            truncated_body.len()
        )),
    ]);
    let proxy = proxy("outcomes", engine.port);
    let req = post(
        "/v1/chat/completions",
        "",
        r#"{"model":"qwen-think","messages":[]}"#,
    );
    assert!(proxy.ask(&req).starts_with("HTTP/1.1 429 "));
    assert!(proxy.ask(&req).starts_with("HTTP/1.1 503 "));
    assert!(proxy.ask(&req).starts_with("HTTP/1.1 200 "));
    let state = proxy.state_when(|s| s.active.is_empty() && s.finished.len() == 1);
    assert_eq!(state.http_4xx_total, 1);
    assert_eq!(state.http_5xx_total, 1);
    assert_eq!(state.errors_total, 2);
    assert_eq!(state.aborts_total, 0);
    assert_eq!(state.truncated_total, 1);
    assert_eq!(state.finished[0]["timings"]["finish_reason"], "length");
    assert_eq!(
        state.finished[0]["usage"]["completion_tokens_details"]["reasoning_tokens"],
        96
    );
}

#[test]
fn a_body_is_waited_for_and_a_protocol_change_is_joined_through() {
    let engine = engine(vec![
        answer("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"),
        Box::new(|mut stream| {
            stream
                .write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\r\n")
                .unwrap();
            let mut ping = [0u8; 4];
            stream.read_exact(&mut ping).unwrap();
            assert_eq!(&ping, b"ping");
            stream.write_all(b"pong").unwrap();
        }),
    ]);
    let proxy = proxy("upgrade", engine.port);
    // curl sends this with a large body and waits for the go-ahead.
    let mut client = TcpStream::connect(proxy.address).unwrap();
    client.set_read_timeout(Some(WAIT)).unwrap();
    client
        .write_all(b"POST /v1/embeddings HTTP/1.1\r\nHost: localhost\r\nExpect: 100-continue\r\nContent-Length: 4\r\n\r\n")
        .unwrap();
    let mut interim = [0u8; 25];
    client.read_exact(&mut interim).unwrap();
    assert_eq!(&interim, b"HTTP/1.1 100 Continue\r\n\r\n");
    client.write_all(b"body").unwrap();
    let mut reply = String::new();
    client.read_to_string(&mut reply).unwrap();
    assert!(reply.ends_with("\r\n\r\nok"));
    let (sent, body) = engine.requests.recv_timeout(WAIT).unwrap();
    assert_eq!(
        (sent.get("expect"), body.as_slice()),
        (None, b"body".as_slice())
    );

    let mut client = TcpStream::connect(proxy.address).unwrap();
    client.set_read_timeout(Some(WAIT)).unwrap();
    client
        .write_all(b"GET /ws HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n")
        .unwrap();
    let mut held = Vec::new();
    let head = read_head(&mut &client, &mut held, || false).unwrap();
    assert_eq!(head.line, "HTTP/1.1 101 Switching Protocols");
    client.write_all(b"ping").unwrap();
    let mut pong = [0u8; 4];
    client.read_exact(&mut pong).unwrap();
    assert_eq!(&pong, b"pong");
    let (sent, _) = engine.requests.recv_timeout(WAIT).unwrap();
    assert_eq!(sent.get("connection"), Some("Upgrade"));
    assert_eq!(
        sent.get("host"),
        Some(format!("127.0.0.1:{}", engine.port).as_str())
    );
}

#[test]
fn a_body_is_read_by_its_length_its_chunks_or_its_close() {
    let read = |framing, wire: &[u8], step: usize| {
        // The wire in pieces of `step` bytes, as a slow engine sends it.
        struct Slow(Vec<u8>, usize);
        impl Read for Slow {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                let n = self.1.min(self.0.len()).min(out.len());
                out[..n].copy_from_slice(&self.0[..n]);
                self.0.drain(..n);
                Ok(n)
            }
        }
        let mut reader = Body {
            source: Slow(wire.to_vec(), step),
            held: Vec::new(),
            framing,
        };
        let mut body = Vec::new();
        loop {
            match reader.next() {
                Ok(Some(piece)) => body.extend(piece),
                Ok(None) => return Ok(String::from_utf8(body).unwrap()),
                Err(error) => return Err(error.kind()),
            }
        }
    };
    let chunked = b"5;name=x\r\nhello\r\n6\r\n world\r\n0\r\nTrailer: 1\r\n\r\nnext";
    for step in [1, 3, 64] {
        assert_eq!(read(Framing::Size, chunked, step).unwrap(), "hello world");
        assert_eq!(read(Framing::Length(4), b"bodynext", step).unwrap(), "body");
        assert_eq!(
            read(Framing::Close, b"to the end", step).unwrap(),
            "to the end"
        );
    }
    assert_eq!(read(Framing::Length(0), b"", 1).unwrap(), "");
    // An engine that stops mid-body did not finish.
    let cut = io::ErrorKind::UnexpectedEof;
    assert_eq!(read(Framing::Length(9), b"body", 2), Err(cut));
    assert_eq!(read(Framing::Size, b"5\r\nhel", 2), Err(cut));
    assert_eq!(read(Framing::Size, b"5\r\nhello\r\n", 2), Err(cut));
    assert_eq!(
        read(Framing::Size, b"zz\r\n", 2),
        Err(io::ErrorKind::InvalidData)
    );
    assert_eq!(
        read(Framing::Size, &[b'1'; 5000], 5000),
        Err(io::ErrorKind::InvalidData)
    );

    let head = |text: &str| Head::parse(text).unwrap();
    assert_eq!(
        Framing::of(
            &head("HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip, Chunked"),
            Framing::Close
        ),
        Framing::Size
    );
    assert_eq!(
        Framing::of(
            &head("HTTP/1.1 200 OK\r\ncontent-length: 12"),
            Framing::Close
        ),
        Framing::Length(12)
    );
    assert_eq!(
        Framing::of(&head("HTTP/1.1 200 OK"), Framing::Close),
        Framing::Close
    );
    assert_eq!(
        head("HTTP/1.1 404 Not Found\r\nA:  b ").headers,
        [("A".into(), "b".into())]
    );
    for bad in [
        "",
        "GET / HTTP/1.1\r\nno colon",
        "GET / HTTP/1.1\r\nbad name: x",
        "GET /\r\n: x",
    ] {
        assert_eq!(Head::parse(bad), None, "{bad:?}");
    }
    // A head is bounded, and a peer that closes first sent none.
    let mut held = vec![b'a'; HEAD_LIMIT + 1];
    let long = read_head(&mut Cursor::new(Vec::new()), &mut held, || false);
    assert_eq!(long.unwrap_err().kind(), io::ErrorKind::InvalidData);
    let none = read_head(&mut Cursor::new(b"GET".to_vec()), &mut Vec::new(), || false);
    assert_eq!(none.unwrap_err().kind(), cut);
    let binary = read_head(
        &mut Cursor::new(b"\xff\r\n\r\n".to_vec()),
        &mut Vec::new(),
        || false,
    );
    assert_eq!(binary.unwrap_err().kind(), io::ErrorKind::InvalidData);
}

#[test]
fn the_ledger_times_the_first_token_and_rates_the_last_seconds() {
    let start = Instant::now();
    let at = |millis: u64| start + Duration::from_millis(millis);
    let mut ledger = Ledger::new("Ollama", 77);
    let n = ledger.begin(Some("m".into()), at(0));
    let waiting = ledger.active(at(900));
    assert_eq!(
        waiting,
        [Active {
            id: "proxy-77-1".into(),
            model: Some("m".into()),
            ..Active::default()
        }]
    );
    let said = |prompt, model: Option<&str>| Counts {
        prompt,
        model: model.map(str::to_owned),
        ..Counts::default()
    };
    ledger.progress(n, 1, &said(Some(640), Some("served")), at(1000));
    ledger.progress(n, 1, &said(None, None), at(1100));
    ledger.progress(99, 5, &said(None, None), at(1100));
    let first = &ledger.active(at(1100))[0];
    assert_eq!(
        (first.first_token_ms, first.pieces, first.prompt),
        (Some(1000), 1, Some(640))
    );
    assert_eq!(first.per_second, None, "one token is no rate yet");
    assert_eq!(first.quiet_ms, Some(100));
    // 20 tokens a second for a while, then 5 a second: the rate follows.
    let mut pieces = 1;
    let mut seen = Vec::new();
    for tick in 1..=20u64 {
        pieces += if tick <= 10 { 10 } else { 2 };
        let now = at(1100 + tick * 500);
        ledger.progress(n, pieces, &said(None, None), now);
        seen.push(ledger.active(now)[0].per_second.unwrap());
    }
    assert!((seen[5] - 20.0).abs() < 0.01, "{seen:?}");
    assert!((seen[19] - 4.0).abs() < 0.01, "{seen:?}");
    // The engine gave no speed: the stream's own, tokens after the first.
    let counts = Counts {
        prompt: Some(640),
        cached: Some(9999),
        // The request ran under the name it asked for, and keeps it.
        model: Some("served".into()),
        ..Counts::default()
    };
    ledger.end(
        n,
        Outcome::Completed(Box::new(counts.clone())),
        UNIX_EPOCH + Duration::from_millis(1_700_000_000_250),
    );
    ledger.end(n, Outcome::Completed(Box::new(counts)), UNIX_EPOCH);
    let state = ledger.state(
        "l",
        "t",
        at(20_000),
        UNIX_EPOCH + Duration::from_millis(1500),
    );
    assert_eq!((state.written_ms, state.active.len()), (1500, 0));
    // A cached count above the prompt is no count.
    assert_eq!(state.prompt_tokens_total, None);
    assert_eq!(state.finished.len(), 1);
    let rec = &state.finished[0];
    assert_eq!(rec["provider"], "Ollama");
    assert_eq!(rec["request_id"], "proxy-77-1");
    assert_eq!(rec["observed_at"], 1_700_000_000u64);
    assert_eq!(rec["finished_ms"], 1_700_000_000_250u64);
    assert_eq!(rec["model"], "m");
    assert_eq!(
        rec["usage"],
        json!({"prompt_tokens":640,"completion_tokens":121})
    );
    assert_eq!(rec["timings"]["time_to_first_token_ms"], 1000);
    assert!(
        (rec["timings"]["output_tokens_per_second"].as_f64().unwrap() - 120.0 / 10.1).abs() < 1e-9
    );
    assert!((rec["timings"]["itl_p50_ms"].as_f64().unwrap() - 500.0).abs() < 1e-6);
    assert!((rec["timings"]["itl_p95_ms"].as_f64().unwrap() - 505.0).abs() < 1e-6);
    // A request that failed leaves nothing, and only the last are kept.
    let failed = ledger.begin(None, at(0));
    ledger.end(failed, Outcome::Http5xx, UNIX_EPOCH);
    let bad_req = ledger.begin(None, at(0));
    ledger.end(bad_req, Outcome::Http4xx, UNIX_EPOCH);
    let aborted = ledger.begin(None, at(0));
    ledger.end(aborted, Outcome::ClientAbort, UNIX_EPOCH);
    let counts = Counts {
        prompt: Some(640),
        cached: Some(600),
        ..Counts::default()
    };
    for _ in 0..KEPT + 5 {
        let n = ledger.begin(None, at(0));
        ledger.end(n, Outcome::Completed(Box::new(counts.clone())), UNIX_EPOCH);
    }
    // A request that named no model takes the name its answer gives.
    let unnamed = ledger.begin(None, at(0));
    ledger.progress(unnamed, 0, &said(None, Some("served")), at(1));
    assert_eq!(ledger.active(at(2))[0].model.as_deref(), Some("served"));
    ledger.end(unnamed, Outcome::Http5xx, UNIX_EPOCH);
    let state = ledger.state("l", "t", at(0), UNIX_EPOCH);
    assert_eq!(state.http_4xx_total, 1);
    assert_eq!(state.http_5xx_total, 2);
    assert_eq!(state.errors_total, 3);
    assert_eq!(state.aborts_total, 1);
    assert_eq!(state.finished.len(), KEPT);
    assert_eq!(state.finished[0].get("model"), None);
    assert_eq!(
        state.finished[0]["usage"],
        json!({"prompt_tokens":640,"prompt_tokens_details":{"cached_tokens":600}})
    );
    // The totals count every request, kept or not.
    let all = (KEPT + 5) as u64;
    assert_eq!(state.prompt_tokens_total, Some(640 * all));
    assert_eq!(state.cached_tokens_total, Some(600 * all));
}

#[test]
fn the_state_file_is_private_whole_and_distrusted_when_old() {
    let folder = std::env::temp_dir().join(format!("mlxtop-proxy-state-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let path = State::path_in(&folder.join("deep"), "LM Studio");
    assert!(path.ends_with("deep/proxy-lm-studio.json"));
    assert_eq!(State::read(&path), None);
    let state = State {
        provider: "LM Studio".into(),
        written_ms: 10_000,
        active: vec![Active::default()],
        ..State::default()
    };
    state.write(&path).unwrap();
    state.write(&path).unwrap();
    let read = State::read(&path).unwrap();
    assert!(read.seen_ms > 1_700_000_000_000, "the file's own time");
    assert_eq!(
        State {
            seen_ms: 0,
            ..read.clone()
        },
        state
    );
    // Written long ago by its own account, but the file is fresh: alive.
    assert!(!state.alive(read.seen_ms) && read.alive(read.seen_ms + GONE_MS));
    assert!(!read.alive(read.seen_ms + GONE_MS + 1));
    // An idle proxy touches the file in place of rewriting it.
    let old = SystemTime::now() - Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(old)
        .unwrap();
    assert!(State::read(&path).unwrap().seen_ms < read.seen_ms);
    State::touch(&path).unwrap();
    assert!(State::read(&path).unwrap().seen_ms >= read.seen_ms);
    assert!(State::touch(&path.with_extension("none")).is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&path), mode(path.parent().unwrap())), (0o600, 0o700));
    }
    assert_eq!(
        std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
        1
    );
    // A proxy that died mid-request must not leave it running for ever.
    assert_eq!(state.running(10_000 + STALE_MS).len(), 1);
    assert_eq!(state.running(10_001 + STALE_MS).len(), 0);
    // Not a file, not JSON, or where no file can be written.
    assert_eq!(State::read(&folder), None);
    std::fs::write(&path, "{").unwrap();
    assert_eq!(State::read(&path), None);
    assert!(state.write(&path.join("under-a-file.json")).is_err());
    assert!(state.write(&folder.join("deep")).is_err());
    let _ = std::fs::remove_dir_all(&folder);
    assert!(State::path("Ollama").is_some_and(|path| path.ends_with("mlxtop/proxy-ollama.json")));
}

#[test]
fn the_command_names_an_engine_and_where_it_is() {
    let parse = |words: &[&str]| {
        let args: Vec<String> = words.iter().map(|word| word.to_string()).collect();
        parse_args(&args, &Config::default()).map_err(|error| error.to_string())
    };
    assert_eq!(
        parse(&["proxy", "ollama"]),
        Ok(CliAction::Proxy {
            provider: "Ollama",
            listen: DEFAULT_LISTEN,
            to: Target {
                host: "127.0.0.1".into(),
                port: 11434
            },
        })
    );
    assert_eq!(
        parse(&[
            "proxy",
            "--to",
            "http://[::1]:9000/",
            "lmstudio",
            "--listen",
            "localhost:7000"
        ]),
        Ok(CliAction::Proxy {
            provider: "LM Studio",
            listen: "127.0.0.1:7000".parse().unwrap(),
            to: Target {
                host: "::1".into(),
                port: 9000
            },
        })
    );
    assert_eq!(
        Target::parse("studio.local:1234").unwrap().authority(),
        "studio.local:1234"
    );
    assert_eq!(
        Target::parse("http://[::1]:1").unwrap().authority(),
        "[::1]:1"
    );
    for (words, wrong) in [
        (&["proxy"][..], "proxy needs an engine: mlxtop proxy ENGINE (Ollama, LM Studio, mlx-lm, LocalAI, Jan, GPT4All, Magnitude)"),
        (&["proxy", "splash"], "Splash reports its requests itself and needs no proxy; proxy is for Ollama, LM Studio, mlx-lm, LocalAI, Jan, GPT4All, Magnitude"),
        (&["proxy", "nothing"], "unknown engine: nothing; proxy is for Ollama, LM Studio, mlx-lm, LocalAI, Jan, GPT4All, Magnitude"),
        (&["proxy", "ollama", "jan"], "unknown option for proxy: jan"),
        (&["proxy", "ollama", "--fast"], "unknown option for proxy: --fast"),
        (&["proxy", "ollama", "--to"], "missing address to forward to"),
        (&["proxy", "ollama", "--listen"], "missing listen address"),
        (&["proxy", "ollama", "--to", "https://host:1"], "proxy forwards over plain HTTP only, not https://host:1"),
        (&["proxy", "ollama", "--to", "host"], "--to takes http://HOST:PORT (got \"host\")"),
        (&["proxy", "ollama", "--to", "http://host:0"], "--to takes http://HOST:PORT (got \"http://host:0\")"),
        (&["proxy", "ollama", "--to", "http://host/v1:80"], "--to takes http://HOST:PORT (got \"http://host/v1:80\")"),
        (&["proxy", "ollama", "--to", ":80"], "--to takes http://HOST:PORT (got \":80\")"),
    ] {
        assert_eq!(parse(words), Err(wrong.to_owned()), "{words:?}");
    }
    let refused = parse(&["proxy", "ollama", "--listen", "0.0.0.0:1"]).unwrap_err();
    assert!(
        refused.starts_with("proxy listens on loopback only"),
        "{refused}"
    );
    assert!(
        matches!(parse(&["proxy", "--help"]), Ok(CliAction::Print(help)) if help.contains("mlxtop proxy ENGINE"))
    );
}

#[test]
fn unrelated_validation_errors_do_not_disable_usage_for_later_requests() {
    let invalid = "HTTP/1.1 422 Unprocessable Entity\r\nContent-Length: 2\r\n\r\nno";
    let engine = engine(vec![
        answer(invalid),
        answer(invalid),
        answer("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}"),
    ]);
    let proxy = proxy("invalid", engine.port);
    let request = post("/v1/chat/completions", "", CHAT);
    assert!(parts(&proxy.ask(&request)).0.line.contains("422"));
    proxy.ask(&request);
    let sent: Vec<_> = (0..3)
        .map(|_| String::from_utf8(engine.requests.recv_timeout(WAIT).unwrap().1).unwrap())
        .collect();
    assert!(sent[0].contains("stream_options"));
    assert_eq!(sent[1], CHAT);
    assert!(sent[2].contains("stream_options"));
}
