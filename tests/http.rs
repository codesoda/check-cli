mod common;
use common::*;

struct Server {
    dir: tempfile::TempDir,
    prefix: String,
    port: u16,
    process: Process,
}

fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let prefix = run(dir.path(), &["init", "Web"]);
    let (process, port) = serve(dir.path(), &["serve", "--port", "0"]);
    Server {
        dir,
        prefix,
        port,
        process,
    }
}

fn file(s: &Server) -> Vec<u8> {
    std::fs::read(s.dir.path().join(".check.json")).unwrap()
}

#[test]
fn pages_assets_and_security_headers() {
    let s = server();
    for path in ["/", &format!("/{}", s.prefix), "/app.js", "/style.css"] {
        let r = http(s.port, "GET", path, &[], "");
        assert_eq!(r.status, 200, "{path}");
        assert!(r
            .head
            .contains("content-security-policy: default-src 'none'"));
        assert!(r.head.contains("x-frame-options: deny"));
        assert!(r.head.contains("x-content-type-options: nosniff"));
        assert!(!r.head.contains("access-control-allow"));
    }
    for path in [
        "/../Cargo.toml",
        "/a/b",
        "/%2e%2e/%2e%2e/etc/passwd",
        "/.check.json",
    ] {
        let r = http(s.port, "GET", path, &[], "");
        assert!(
            !r.body.contains("\"history\"") && !r.body.contains("root:"),
            "{path}"
        );
    }
}

#[test]
fn state_and_actions() {
    let s = server();
    let add = format!(
        r#"{{"action":"add","prefix":"{}","title":"From web","type":"question"}}"#,
        s.prefix
    );
    let r = post(s.port, &add);
    assert_eq!(r.status, 200, "{}", r.body);
    let id = json(&r.body)["id"].as_str().unwrap().to_owned();
    for action in [
        format!(r#"{{"action":"respond","id":"{id}","text":"yes"}}"#),
        format!(r#"{{"action":"comment","id":"{id}","text":"note"}}"#),
        format!(r#"{{"action":"done","id":"{id}","text":"ok"}}"#),
        format!(r#"{{"action":"reopen","id":"{id}"}}"#),
    ] {
        assert_eq!(post(s.port, &action).status, 200, "{action}");
    }
    let events = run(s.dir.path(), &["history", &id, "--actor", "user"]);
    assert_eq!(events.lines().count(), 5);

    let state = http(s.port, "GET", "/api/state", &[], "");
    assert_eq!(json(&state.body)["seq"], 6);
    let tag = state
        .head
        .lines()
        .find_map(|l| l.strip_prefix("etag: "))
        .unwrap()
        .to_owned();
    let same = http(s.port, "GET", "/api/state", &[("If-None-Match", &tag)], "");
    assert_eq!(same.status, 304);
    run(s.dir.path(), &["comment", &id, "from cli"]);
    let changed = http(s.port, "GET", "/api/state", &[("If-None-Match", &tag)], "");
    assert_eq!(changed.status, 200);
    assert!(changed.body.contains("from cli"));
}

#[test]
fn rejects_foreign_hosts_and_origins() {
    let s = server();
    let before = file(&s);
    let body = format!(
        r#"{{"action":"add","prefix":"{}","title":"evil","type":"item"}}"#,
        s.prefix
    );
    let port = s.port;
    let rebound = format!("attacker.example:{port}");
    for host in [rebound.as_str(), "localhost:1", "localhost", ""] {
        let r = http(port, "GET", "/api/state", &[("Host", host)], "");
        assert_eq!(r.status, 403, "{host}");
        assert!(!r.body.contains("Web"));
    }
    let origin = format!("http://{rebound}");
    let r = http(
        port,
        "POST",
        "/api/action",
        &[
            ("Host", &rebound),
            ("Origin", &origin),
            ("Content-Type", "application/json"),
        ],
        &body,
    );
    assert_eq!(r.status, 403);
    let other_port = "http://localhost:1";
    let https = format!("https://localhost:{port}");
    let crossed = format!("http://127.0.0.1:{port}");
    for origin in [
        None,
        Some("null"),
        Some("http://evil.example"),
        Some(other_port),
        Some(&https),
        Some(&crossed),
    ] {
        let mut headers = vec![("Content-Type", "application/json")];
        if let Some(o) = origin {
            headers.push(("Origin", o));
        }
        let r = http(port, "POST", "/api/action", &headers, &body);
        assert_eq!(r.status, 403, "{origin:?}");
    }
    assert_eq!(before, file(&s));
    for host in [format!("127.0.0.1:{port}"), format!("[::1]:{port}")] {
        assert_eq!(
            http(port, "GET", "/api/state", &[("Host", &host)], "").status,
            200
        );
    }
}

#[test]
fn rejects_bad_oversized_and_stale_requests() {
    let s = server();
    let p = &s.prefix;
    run(s.dir.path(), &["add", p, "x"]);
    run(s.dir.path(), &["done", &format!("{p}-0001")]);
    let before = file(&s);
    let origin = format!("http://localhost:{}", s.port);
    // A form post cannot set a JSON content type without a preflight.
    let form = http(
        s.port,
        "POST",
        "/api/action",
        &[("Origin", &origin), ("Content-Type", "text/plain")],
        r#"{"action":"reopen","id":"x-1"}"#,
    );
    assert_eq!(form.status, 415);
    let huge = format!(
        r#"{{"action":"comment","id":"{p}-0001","text":"{}"}}"#,
        "a".repeat(200_000)
    );
    assert_eq!(post(s.port, &huge).status, 413);
    for body in [
        "",
        "{",
        "[]",
        r#"{"action":"nuke"}"#,
        r#"{"action":"reopen","id":"a","actor":"agent"}"#,
    ] {
        let r = post(s.port, body);
        assert!(matches!(r.status, 400 | 422), "{body}: {}", r.status);
    }
    for (body, error) in [
        (
            format!(r#"{{"action":"done","id":"{p}-0001"}}"#),
            "already done",
        ),
        (
            format!(r#"{{"action":"respond","id":"{p}-0001","text":"x"}}"#),
            "already done",
        ),
        (
            r#"{"action":"comment","id":"../../etc-1","text":"x"}"#.into(),
            "unknown",
        ),
        (
            format!(r#"{{"action":"comment","id":"{p}-0001","text":"  "}}"#),
            "empty",
        ),
    ] {
        let r = post(s.port, &body);
        assert_eq!(r.status, 400, "{body}");
        assert!(r.body.contains(error), "{}", r.body);
    }
    assert_eq!(before, file(&s));
}

#[test]
fn a_damaged_file_is_reported_not_replaced() {
    let s = server();
    std::fs::write(s.dir.path().join(".check.json"), "junk").unwrap();
    let r = http(s.port, "GET", "/api/state", &[], "");
    assert_eq!(r.status, 500);
    assert!(r.body.contains("invalid check file"));
    assert_eq!(file(&s), b"junk");
}

#[test]
fn open_reuses_only_the_same_workspace() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let pa = run(a.path(), &["init", "A"]);
    run(b.path(), &["init", "B"]);
    // Take a free port, then let both workspaces ask for it.
    let (first, port) = serve(a.path(), &["open", &pa, "--port", "0"]);
    let port_arg = port.to_string();
    let mut reuse = Process::start(a.path(), &["open", &pa, "--port", &port_arg]);
    assert_eq!(
        reuse.stderr.recv_timeout(WAIT).unwrap(),
        format!("http://localhost:{port}/{pa}")
    );
    assert!(reuse.exit().success());
    let (_second, other) = serve(b.path(), &["open", "--port", &port_arg]);
    assert_ne!(other, port);
    assert!(http(other, "GET", "/api/state", &[], "")
        .body
        .contains("\"B\""));
    let third = Process::start(b.path(), &["open", "--port", &port_arg]);
    let again = third.stderr.recv_timeout(WAIT).unwrap();
    assert_eq!(again, format!("http://localhost:{other}/"));
    // `serve` never silently moves to another port.
    fails(b.path(), &["serve", "--port", &port_arg], "cannot listen");
    drop(first);
}

#[cfg(unix)]
#[test]
fn shuts_down_on_signals_even_with_an_open_connection() {
    for signal in ["-INT", "-TERM"] {
        let mut s = server();
        let _idle = std::net::TcpStream::connect(("127.0.0.1", s.port)).unwrap();
        s.process.signal(signal);
        assert!(s.process.exit().success(), "{signal}");
        assert!(std::net::TcpStream::connect(("127.0.0.1", s.port)).is_err());
    }
}

#[test]
fn a_page_from_another_workspace_cannot_write() {
    let s = server();
    let before = file(&s);
    let state = http(s.port, "GET", "/api/state", &[], "");
    let workspace = json(&state.body)["workspace"].as_str().unwrap().to_owned();
    let origin = format!("http://localhost:{}", s.port);
    let body = format!(
        r#"{{"action":"add","prefix":"{}","title":"x","type":"item"}}"#,
        s.prefix
    );
    let send = |id: &str| {
        let headers = [
            ("Content-Type", "application/json"),
            ("Origin", origin.as_str()),
            ("X-Check-Workspace", id),
        ];
        http(s.port, "POST", "/api/action", &headers, &body).status
    };
    assert_eq!(send("someone-else"), 409);
    assert_eq!(before, file(&s));
    assert_eq!(send(&workspace), 200);
}

#[test]
fn open_fails_clearly_when_its_ports_are_busy() {
    // Find 16 consecutive ports that this test can hold.
    let (start, _held) = (20000..60000)
        .step_by(16)
        .find_map(|start| {
            let held: Vec<_> = (start..start + 16)
                .map(|p| std::net::TcpListener::bind(("127.0.0.1", p)))
                .collect::<Result<_, _>>()
                .ok()?;
            Some((start, held))
        })
        .expect("no free port range");
    let d = tempfile::tempdir().unwrap();
    run(d.path(), &["init", "Busy"]);
    let mut p = Process::start(d.path(), &["open", "--port", &start.to_string()]);
    assert!(!p.exit().success());
    assert!(p.stderr.recv_timeout(WAIT).unwrap().contains("all busy"));
}

#[cfg(unix)]
#[test]
fn shutdown_does_not_wait_for_a_held_lock() {
    let mut s = server();
    let lock = std::fs::File::open(s.dir.path().join(".check.lock")).unwrap();
    lock.lock().unwrap();
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", s.port)).unwrap();
    let request = format!(
        "GET /api/state HTTP/1.1\r\nHost: localhost:{}\r\n\r\n",
        s.port
    );
    std::io::Write::write_all(&mut stream, request.as_bytes()).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    let start = std::time::Instant::now();
    s.process.signal("-TERM");
    assert!(s.process.exit().success());
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
}
