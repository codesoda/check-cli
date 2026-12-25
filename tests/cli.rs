mod common;
use common::*;
use std::path::Path;

fn workspace() -> (tempfile::TempDir, String) {
    let d = tempfile::tempdir().unwrap();
    let p = run(d.path(), &["init", "Example"]);
    (d, p)
}

fn add(dir: &Path, p: &str, args: &[&str]) -> String {
    let mut all = vec!["add", p];
    all.extend(args);
    all.push("--json");
    json(&run(dir, &all))["id"].as_str().unwrap().to_owned()
}

#[test]
fn roundtrip() {
    let (d, p) = workspace();
    let d = d.path();
    assert_eq!(p, run(d, &["init", "  example "]));
    let id = add(
        d,
        &p,
        &["A question", "--type", "question", "--assign", "user"],
    );
    assert_eq!(id, format!("{p}-0001"));
    run(d, &["respond", &id, "yes", "--actor", "user"]);
    let v = json(&run(d, &["show", &id]));
    assert_eq!(v["response"], "yes");
    assert_eq!(v["status"], "open");
    run(d, &["comment", &id, "line one\nline two — ünïcode 🎉"]);
    run(d, &["done", &id, "accepted"]);
    assert!(run(d, &["list", &p]).is_empty());
    assert!(run(d, &["list", &p, "--done"]).contains(&id));
    assert!(run(d, &["list", &p, "--all"]).contains(&id));
    run(d, &["reopen", &id]);
    run(d, &["edit", &id, "Better question"]);
    run(d, &["assign", &id, "sam"]);
    run(d, &["type", &id, "made-up"]);
    assert_eq!(
        run(d, &["list", &p]),
        format!("[ ] {id} made-up Better question @sam")
    );
    let history = run(d, &["history", &p]);
    let seqs: Vec<u64> = history
        .lines()
        .map(|l| json(l)["seq"].as_u64().unwrap())
        .collect();
    assert_eq!(seqs, (1..=9).collect::<Vec<_>>());
    assert_eq!(run(d, &["history", &id, "--since", "7"]).lines().count(), 2);
    assert_eq!(run(d, &["history", "--actor", "user"]).lines().count(), 1);
}

#[test]
fn lists_types_rename_clear_archive() {
    let (d, p) = workspace();
    let d = d.path();
    let a = add(d, &p, &["one", "--type", "task"]);
    add(d, &p, &["two", "--type", "idea"]);
    run(d, &["done", &a]);
    assert_eq!(run(d, &["lists"]), format!("{p} 1/2 Example"));
    assert_eq!(
        run(d, &["types", &p]),
        "idea 1 open 0 done\ntask 0 open 1 done"
    );
    assert_eq!(json(&run(d, &["types", "--json"]))["task"]["done"], 1);
    run(d, &["rename", &p, "Renamed"]);
    assert_eq!(run(d, &["init", "renamed"]), p);
    run(d, &["remove", &a]);
    fails(d, &["done", &a], "removed");
    run(d, &["clear", &p]);
    assert!(run(d, &["list", &p, "--all"]).is_empty());
    assert!(add(d, &p, &["three"]).ends_with("0003"));
    run(d, &["archive", &p]);
    fails(d, &["add", &p, "four"], "archived");
    assert!(run(d, &["lists"]).ends_with("(archived)"));
    assert!(run(d, &["list"]).is_empty(), "archived lists are hidden");
    assert!(!run(d, &["list", &p]).is_empty());
    assert!(run(d, &["history", &p]).contains("list.archived"));
}

#[test]
fn relationships_filters_and_grouping() {
    let (d, p) = workspace();
    let d = d.path();
    let a = add(d, &p, &["base", "--assign", "agent"]);
    let b = add(d, &p, &["child", "--parent", &a]);
    let c = add(d, &p, &["waits", "--depends-on", &format!("{a},{b}")]);
    assert!(run(d, &["list", &p, "--blocked"]).contains(&c));
    assert!(!run(d, &["list", &p, "--ready"]).contains(&c));
    let tree = run(d, &["list", &p, "--tree"]);
    assert!(tree
        .lines()
        .any(|l| l.starts_with("  [ ]") && l.contains(&b)));
    let base = json(&run(d, &["show", &a]));
    assert_eq!(base["children"][0], b.as_str());
    assert_eq!(base["blocks"][0], c.as_str());
    let listed = json(&run(d, &["list", &p, "--json"]));
    assert_eq!(listed[2]["blocked"], true);
    assert!(run(d, &["list", &p, "--group-by", "assignee"]).contains("unassigned:"));
    assert!(run(d, &["list", &p, "--group-by", "type"]).starts_with("item:"));
    assert_eq!(
        run(d, &["list", &p, "--assign", "agent"]).lines().count(),
        1
    );

    fails(d, &["depend", &a, &c], "cycle");
    fails(d, &["parent", &a, &b], "cycle");
    fails(d, &["depend", &a, "nope-0001"], "unknown");
    fails(d, &["depend", &a], "required");
    fails(d, &["parent", &a], "required");
    run(d, &["done", &a]);
    run(d, &["done", &b]);
    assert!(run(d, &["list", &p, "--ready"]).contains(&c));
    run(d, &["depend", &c, "--clear"]);
    run(d, &["parent", &b, "--clear"]);
    assert_eq!(json(&run(d, &["show", &c]))["depends_on"], json("[]"));

    let other = run(d, &["init", "Other"]);
    let x = add(d, &other, &["cross", "--depends-on", &c]);
    assert_eq!(json(&run(d, &["show", &x]))["blocked_by"][0], c.as_str());
    fails(d, &["parent", &x, &c], "same list");
}

#[test]
fn options_with_commas() {
    let (d, p) = workspace();
    let id = add(
        d.path(),
        &p,
        &["pick", "--options", "a,b", "--option", "c, and d"],
    );
    let v = json(&run(d.path(), &["show", &id]));
    assert_eq!(v["options"], json(r#"["a","b","c, and d"]"#));
}

#[test]
fn errors_are_clean_and_do_not_write() {
    let (d, p) = workspace();
    let d = d.path();
    let before = std::fs::read(d.join(".check.json")).unwrap();
    fails(d, &["show", "nope"], "invalid item ID");
    fails(d, &["show", &format!("{p}-9999")], "unknown item");
    fails(d, &["add", "ffffff", "x"], "unknown list");
    fails(d, &["add", &p, "  "], "empty");
    fails(d, &["add", &p, "x", "--actor", ""], "actor");
    fails(d, &["list", "ffffff"], "unknown list");
    fails(d, &["history", "ffffff"], "unknown list or item");
    fails(d, &["watch", "ffffff"], "unknown list or item");
    fails(d, &["open", "ffffff"], "unknown list");
    assert_eq!(before, std::fs::read(d.join(".check.json")).unwrap());
    std::fs::write(d.join(".check.json"), "{ broken").unwrap();
    fails(d, &["lists"], "invalid check file");
    fails(d, &["init", "New"], "invalid check file");
    assert_eq!(std::fs::read(d.join(".check.json")).unwrap(), b"{ broken");
}

#[test]
fn workspaces_and_file_overrides() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    assert!(run(a.path(), &["lists"]).is_empty());
    assert_eq!(
        std::fs::read_dir(a.path()).unwrap().count(),
        0,
        "reads create nothing"
    );
    run(a.path(), &["init", "A"]);
    assert!(run(b.path(), &["lists"]).is_empty());
    // No parent discovery.
    let child = a.path().join("child");
    std::fs::create_dir(&child).unwrap();
    assert!(run(&child, &["lists"]).is_empty());
    let file = a.path().join(".check.json");
    let file = file.to_str().unwrap();
    assert!(run(b.path(), &["--file", file, "lists"]).ends_with(" A"));
    let env = command(b.path(), &["lists"])
        .env("CHECK_FILE", file)
        .output()
        .unwrap();
    assert!(String::from_utf8(env.stdout).unwrap().contains(" A"));
}

#[cfg(unix)]
#[test]
fn symlinked_and_read_only_files() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let (d, _) = workspace();
    let other = tempfile::tempdir().unwrap();
    let link = other.path().join(".check.json");
    symlink(d.path().join(".check.json"), &link).unwrap();
    run(other.path(), &["init", "Through link"]);
    assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
    assert!(run(d.path(), &["lists"]).contains("Through link"));

    let file = d.path().join(".check.json");
    let mode = |m| std::fs::set_permissions(&file, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o600);
    run(d.path(), &["init", "Keeps mode"]);
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    mode(0o400);
    fails(d.path(), &["init", "Denied"], "read-only");
}

#[test]
fn many_processes_write_concurrently() {
    let (d, p) = workspace();
    let children: Vec<_> = (0..40)
        .map(|n| {
            command(d.path(), &["add", &p, &format!("item {n}")])
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    for mut child in children {
        assert!(child.wait().unwrap().success());
    }
    let ids: std::collections::BTreeSet<String> = run(d.path(), &["list", &p])
        .lines()
        .map(|l| l.split_whitespace().nth(2).unwrap().to_owned())
        .collect();
    assert_eq!(ids.len(), 40);
    let store = json(&std::fs::read_to_string(d.path().join(".check.json")).unwrap());
    assert_eq!(store["seq"], 41);
    assert_eq!(store["history"].as_array().unwrap().len(), 41);
}

#[test]
fn closed_pipe_is_quiet() {
    let (d, p) = workspace();
    for n in 0..50 {
        run(d.path(), &["add", &p, &format!("{n} {}", "x".repeat(400))]);
    }
    let mut child = command(d.path(), &["history"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Writers and readers together, repeated. On Windows a replace can collide
/// with another process that has the file open.
#[test]
fn replacing_the_file_survives_concurrent_access() {
    let (d, p) = workspace();
    for round in 0..8 {
        let children: Vec<_> = (0..40)
            .map(|n| {
                let args: &[&str] = if n % 2 == 0 {
                    &["add", &p, "x"]
                } else {
                    &["list", &p]
                };
                command(d.path(), args)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::piped())
                    .spawn()
                    .unwrap()
            })
            .collect();
        let errors: Vec<String> = children
            .into_iter()
            .map(|c| c.wait_with_output().unwrap())
            .filter(|o| !o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stderr).into_owned())
            .collect();
        let exists = d.path().join(".check.json").exists();
        assert!(
            errors.is_empty(),
            "round {round}, file exists: {exists}: {errors:#?}"
        );
    }
    assert_eq!(run(d.path(), &["list", &p]).lines().count(), 160);
}
