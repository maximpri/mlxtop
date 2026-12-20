// SPDX-License-Identifier: MIT
use super::{
    http_request_with, never_asked, pooled_agent, Endpoint, PollContext, MAX_HTTP_RESPONSE_BYTES,
};
use crate::runtime_diagnostics::ProbeIssue;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

fn serve_once(
    handle: impl FnOnce(std::net::TcpStream) + Send + 'static,
) -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let thread = thread::spawn(move || {
        if let Ok((stream, _)) = listener.accept() {
            handle(stream);
        }
    });
    (port, thread)
}

#[test]
fn pooled_agent_reuses_keep_alive_connection_across_requests() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepts = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&accepts);
    let server = thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            seen.fetch_add(1, Ordering::SeqCst);
            let mut stream = stream;
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut buf = [0_u8; 1024];
            let mut served = 0;
            while served < 2 {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let body = b"ok";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.write_all(body);
                        served += 1;
                    }
                }
            }
            if served >= 2 {
                break;
            }
        }
    });
    let agent = pooled_agent();
    let r1 = http_request_with(
        &agent,
        ("127.0.0.1", port),
        "GET",
        "/a",
        &[],
        None,
        PollContext::default(),
    )
    .unwrap();
    let r2 = http_request_with(
        &agent,
        ("127.0.0.1", port),
        "GET",
        "/b",
        &[],
        None,
        PollContext::default(),
    )
    .unwrap();
    assert_eq!(r1.status, 200);
    assert_eq!(r1.body, "ok");
    assert_eq!(r2.status, 200);
    assert_eq!(r2.body, "ok");
    assert_eq!(accepts.load(Ordering::SeqCst), 1);
    server.join().unwrap();
}

#[test]
fn slow_responses_time_out_and_oversized_responses_are_rejected() {
    let (port, server) = serve_once(|mut stream| {
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n");
        for _ in 0..40 {
            if stream.write_all(b"x").is_err() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
    });
    let agent = pooled_agent();
    let started = Instant::now();
    let reply = http_request_with(
        &agent,
        ("127.0.0.1", port),
        "GET",
        "/health",
        &[],
        None,
        PollContext::default(),
    );
    assert!(matches!(reply, Err(ProbeIssue::Timeout)));
    assert!(started.elapsed() < Duration::from_millis(2600));
    server.join().unwrap();

    let (big_port, big_server) = serve_once(|mut stream| {
        let mut req = [0_u8; 512];
        let _ = stream.read(&mut req);
        let len = MAX_HTTP_RESPONSE_BYTES + 16;
        let _ = stream.write_all(
            format!("HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        );
        let chunk = vec![b'a'; 64 * 1024];
        let mut sent = 0;
        while sent < len {
            let n = chunk.len().min(len - sent);
            if stream.write_all(&chunk[..n]).is_err() {
                break;
            }
            sent += n;
        }
    });
    let big = http_request_with(
        &agent,
        ("127.0.0.1", big_port),
        "GET",
        "/big",
        &[],
        None,
        PollContext::default(),
    );
    assert!(matches!(big, Err(ProbeIssue::ResponseTooLarge)));
    big_server.join().unwrap();
}

#[test]
fn non_200_responses_and_headers_are_returned_without_error() {
    let (port, server) = serve_once(|mut stream| {
        let mut req = [0_u8; 512];
        let _ = stream.read(&mut req);
        let body = r#"{"error":"unauthorized"}"#;
        let _ = stream.write_all(
            format!(
                "HTTP/1.1 401 Unauthorized\r\nSet-Cookie: session=abc\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        );
    });
    let agent = pooled_agent();
    let resp = http_request_with(
        &agent,
        ("127.0.0.1", port),
        "POST",
        "/admin/api/login",
        &[("Content-Type", "application/json")],
        Some("{}"),
        PollContext::default(),
    )
    .unwrap();
    assert_eq!(resp.status, 401);
    assert_eq!(resp.header("set-cookie"), Some("session=abc"));
    assert_eq!(resp.body, r#"{"error":"unauthorized"}"#);
    server.join().unwrap();
}

#[test]
fn never_asked_routes_are_refused_by_client_and_endpoint() {
    assert!(never_asked("/flush_cache"));
    assert!(never_asked("/upstream/foo"));
    let agent = pooled_agent();
    assert!(matches!(
        http_request_with(
            &agent,
            ("127.0.0.1", 8080),
            "GET",
            "/flush_cache",
            &[],
            None,
            PollContext::default(),
        ),
        Err(ProbeIssue::InvalidEndpoint)
    ));
    let endpoint = Endpoint::default();
    assert!(matches!(
        endpoint.get(8080, "/health_generate"),
        Err(ProbeIssue::InvalidEndpoint)
    ));
    assert_eq!(
        PollContext::default().budget(Duration::from_secs(2)),
        Some(Duration::from_secs(2))
    );
    endpoint.with_poll(PollContext::with_budget(Duration::from_millis(500)), || {
        assert!(
            endpoint.poll.get().budget(Duration::from_secs(2)).unwrap()
                <= Duration::from_millis(500)
        );
    });
    assert!(endpoint.poll.get().deadline.is_none());
}
