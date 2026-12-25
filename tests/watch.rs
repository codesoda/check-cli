mod common;
use common::*;
use std::time::Duration;

fn seq(line: &str) -> u64 {
    json(line)["seq"].as_u64().unwrap()
}

fn quiet(p: &Process) {
    assert!(p.stdout.recv_timeout(Duration::from_millis(700)).is_err());
}

#[test]
fn replays_then_follows_without_gaps_or_duplicates() {
    let d = tempfile::tempdir().unwrap();
    let d = d.path();
    let p = run(d, &["init", "Watched"]);
    run(d, &["add", &p, "before"]);
    let replay = Process::start(d, &["watch", "--since", "0"]);
    assert_eq!(seq(&replay.line()), 1);
    assert_eq!(seq(&replay.line()), 2);
    // Writes faster than the polling interval all arrive, in order.
    for n in 0..30 {
        run(d, &["add", &p, &format!("fast {n}")]);
    }
    for want in 3..=32 {
        assert_eq!(seq(&replay.line()), want);
    }
    quiet(&replay);
    let again = Process::start(d, &["watch", "--since", "30"]);
    assert_eq!(seq(&again.line()), 31);
    assert_eq!(seq(&again.line()), 32);
    // The emitted line is exactly the persisted event.
    run(
        d,
        &["comment", &format!("{p}-0001"), "hi", "--actor", "user"],
    );
    assert_eq!(again.line(), run(d, &["history", "--since", "32"]));
}

#[test]
fn starts_at_now_and_filters() {
    let d = tempfile::tempdir().unwrap();
    let d = d.path();
    // No state file yet: the watcher waits for it.
    let early = Process::start(d, &["watch"]);
    std::thread::sleep(Duration::from_millis(500));
    let p = run(d, &["init", "One"]);
    assert_eq!(seq(&early.line()), 1);
    let q = run(d, &["init", "Two"]);
    assert_eq!(seq(&early.line()), 2);

    let filtered = Process::start(d, &["watch", &p, "--actor", "user"]);
    std::thread::sleep(Duration::from_millis(500));
    run(d, &["add", &q, "other list", "--actor", "user"]);
    run(d, &["add", &p, "agent event"]);
    run(d, &["add", &p, "user event", "--actor", "user"]);
    let event = json(&filtered.line());
    assert_eq!(event["data"]["title"], "user event");
    assert_eq!(event["actor"], "user");
    quiet(&filtered);
}

#[test]
fn reports_a_damaged_file_and_exits() {
    let d = tempfile::tempdir().unwrap();
    run(d.path(), &["init", "A"]);
    let mut w = Process::start(d.path(), &["watch", "--since", "0"]);
    w.line();
    std::fs::write(d.path().join(".check.json"), "junk").unwrap();
    assert!(!w.exit().success());
    assert!(w
        .stderr
        .recv_timeout(WAIT)
        .unwrap()
        .contains("invalid check file"));
    quiet(&w);
}

#[cfg(unix)]
#[test]
fn stops_cleanly_on_signals() {
    for signal in ["-INT", "-TERM"] {
        let d = tempfile::tempdir().unwrap();
        run(d.path(), &["init", "A"]);
        let mut w = Process::start(d.path(), &["watch", "--since", "0"]);
        w.line();
        w.signal(signal);
        assert!(w.exit().success(), "{signal}");
    }
}

#[test]
fn exits_when_the_reader_goes_away() {
    let d = tempfile::tempdir().unwrap();
    run(d.path(), &["init", "A"]);
    let mut child = command(d.path(), &["watch"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    std::thread::sleep(Duration::from_millis(500));
    run(d.path(), &["init", "B"]);
    let start = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        assert!(start.elapsed() < WAIT);
        std::thread::sleep(Duration::from_millis(20));
    }
}
