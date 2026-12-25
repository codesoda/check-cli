#![allow(dead_code)]
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::Path,
    process::{Child, Command, Output, Stdio},
    sync::mpsc::{channel, Receiver},
    time::Duration,
};

pub const WAIT: Duration = Duration::from_secs(10);

pub fn command(dir: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_check"));
    c.current_dir(dir)
        .args(args)
        .env_remove("CHECK_FILE")
        .env("CHECK_NO_BROWSER", "1");
    c
}

pub fn output(dir: &Path, args: &[&str]) -> Output {
    command(dir, args).output().unwrap()
}

pub fn run(dir: &Path, args: &[&str]) -> String {
    let o = output(dir, args);
    assert!(
        o.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout).unwrap().trim_end().to_owned()
}

pub fn fails(dir: &Path, args: &[&str], needle: &str) {
    let o = output(dir, args);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success(), "{args:?} succeeded");
    assert!(o.stdout.is_empty(), "{args:?} wrote to stdout");
    assert!(err.contains(needle), "{args:?}: {err}");
}

pub fn json(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

/// A child process with line readers. Killed on drop.
pub struct Process {
    pub child: Child,
    pub stdout: Receiver<String>,
    pub stderr: Receiver<String>,
}

fn lines(reader: impl Read + Send + 'static) -> Receiver<String> {
    let (send, receive) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(reader).lines().map_while(Result::ok) {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    receive
}

impl Process {
    pub fn start(dir: &Path, args: &[&str]) -> Self {
        let mut child = command(dir, args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = lines(child.stdout.take().unwrap());
        let stderr = lines(child.stderr.take().unwrap());
        Self {
            child,
            stdout,
            stderr,
        }
    }

    pub fn line(&self) -> String {
        self.stdout.recv_timeout(WAIT).expect("no output line")
    }

    pub fn exit(&mut self) -> std::process::ExitStatus {
        let start = std::time::Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(start.elapsed() < WAIT, "process did not exit");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[cfg(unix)]
    pub fn signal(&self, name: &str) {
        let status = Command::new("kill")
            .args([name, &self.child.id().to_string()])
            .status()
            .unwrap();
        assert!(status.success());
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Start a server and wait for its URL.
pub fn serve(dir: &Path, args: &[&str]) -> (Process, u16) {
    let p = Process::start(dir, args);
    let url = p.stderr.recv_timeout(WAIT).expect("no server URL");
    let port = url
        .strip_prefix("http://localhost:")
        .and_then(|r| r.split('/').next())
        .and_then(|r| r.parse().ok())
        .unwrap_or_else(|| panic!("unexpected: {url}"));
    (p, port)
}

pub struct Response {
    pub status: u16,
    pub head: String,
    pub body: String,
}

pub fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Response {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(WAIT)).unwrap();
    let mut request = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\n");
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        request += &format!("Host: localhost:{port}\r\n");
    }
    for (k, v) in headers {
        request += &format!("{k}: {v}\r\n");
    }
    request += &format!("Content-Length: {}\r\n\r\n{body}", body.len());
    // The server may reject an oversized body before reading all of it.
    let _ = stream.write_all(request.as_bytes());
    let mut raw = vec![];
    let _ = stream.read_to_end(&mut raw);
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").expect("no HTTP response");
    Response {
        status: head[9..12].parse().unwrap(),
        head: head.to_lowercase(),
        body: body.to_owned(),
    }
}

pub fn post(port: u16, body: &str) -> Response {
    let origin = format!("http://localhost:{port}");
    http(
        port,
        "POST",
        "/api/action",
        &[("Content-Type", "application/json"), ("Origin", &origin)],
        body,
    )
}
