//! Check: shared working memory for humans and agents.
//!
//! One JSON file holds current state and history. Every mutation goes through
//! `transaction`, for the CLI and the HTTP API alike.

use anyhow::{anyhow, bail, Context, Result};
use axum::{
    extract::{DefaultBodyLimit, Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Read, Write},
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tokio::net::TcpListener;

const DEFAULT_PORT: u16 = 7345;
/// How many ports `open` searches for a reusable or free port.
const PORT_SPAN: u16 = 16;
const MAX_TITLE: usize = 500;
const MAX_NAME: usize = 64;
const MAX_TEXT: usize = 20_000;
const MAX_OPTIONS: usize = 20;
const MAX_DEPENDENCIES: usize = 100;
const MAX_BODY: usize = 128 * 1024;
/// Sent by the page so that it can never write into a different workspace.
const WORKSPACE_HEADER: &str = "x-check-workspace";
const POLL: Duration = Duration::from_millis(250);
const LOCK_WAIT: Duration = Duration::from_secs(10);

// ---------------------------------------------------------------- CLI

#[derive(Parser)]
#[command(
    name = "check",
    version,
    about = "Shared working memory for humans and agents"
)]
struct Cli {
    /// State file for this workspace
    #[arg(long, global = true, env = "CHECK_FILE", default_value = ".check.json")]
    file: PathBuf,
    /// Who is acting (default: agent). Filters `watch` and `history`
    #[arg(long, global = true)]
    actor: Option<String>,
    /// Print machine-readable JSON
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, ValueEnum)]
enum Group {
    Type,
    Assignee,
}

#[derive(Args, Clone, Default)]
struct Filter {
    /// Only this type
    #[arg(long = "type")]
    kind: Option<String>,
    /// Only this assignee
    #[arg(long = "assign")]
    assignee: Option<String>,
    /// Only open items (default)
    #[arg(long, conflicts_with_all = ["done", "all"])]
    open: bool,
    /// Only completed items
    #[arg(long, conflicts_with = "all")]
    done: bool,
    /// Open and completed items
    #[arg(long)]
    all: bool,
    /// Open items with no unfinished dependency
    #[arg(long, conflicts_with_all = ["blocked", "done"])]
    ready: bool,
    /// Open items waiting on a dependency
    #[arg(long, conflicts_with = "done")]
    blocked: bool,
    /// Indent children under parents
    #[arg(long, conflicts_with = "group_by")]
    tree: bool,
    /// Group the output under headings
    #[arg(long)]
    group_by: Option<Group>,
}

#[derive(Subcommand)]
enum Command {
    /// Create a list, or print the prefix of the list with this title
    Init { title: String },
    /// Show all lists
    Lists,
    /// Show items
    List {
        prefix: Option<String>,
        #[command(flatten)]
        filter: Filter,
    },
    /// Add an item to a list
    Add {
        prefix: String,
        title: String,
        #[arg(long = "type", default_value = "item")]
        kind: String,
        #[arg(long = "assign")]
        assignee: Option<String>,
        #[arg(long)]
        parent: Option<String>,
        #[arg(long, value_delimiter = ',')]
        depends_on: Vec<String>,
        /// Suggested answers, comma separated
        #[arg(long, value_delimiter = ',')]
        options: Vec<String>,
        /// One suggested answer that may contain commas (repeatable)
        #[arg(long)]
        option: Vec<String>,
        #[arg(long)]
        detail: Option<String>,
    },
    /// Show one item as JSON, with its relationships
    Show { id: String },
    /// Change an item title
    Edit { id: String, title: String },
    /// Complete an item
    Done {
        id: String,
        resolution: Option<String>,
    },
    /// Reopen a completed item
    Reopen { id: String },
    /// Add a comment
    Comment { id: String, text: String },
    /// Answer an item without completing it
    Respond { id: String, response: String },
    /// Set the assignee
    Assign { id: String, assignee: String },
    /// Set the type
    Type { id: String, kind: String },
    /// Set or clear the parent
    Parent {
        id: String,
        #[arg(required_unless_present = "clear", conflicts_with = "clear")]
        parent: Option<String>,
        #[arg(long)]
        clear: bool,
    },
    /// Replace or clear the dependencies
    Depend {
        id: String,
        #[arg(
            value_delimiter = ',',
            required_unless_present = "clear",
            conflicts_with = "clear"
        )]
        dependencies: Vec<String>,
        #[arg(long)]
        clear: bool,
    },
    /// Remove an item (history is kept)
    Remove { id: String },
    /// Remove every item in a list (history and numbering are kept)
    Clear { prefix: String },
    /// Rename a list (the prefix does not change)
    Rename { prefix: String, title: String },
    /// Archive a list, making it read-only
    Archive { prefix: String },
    /// Count items by type
    Types { prefix: Option<String> },
    /// Print past events as JSONL
    History {
        target: Option<String>,
        /// Only events after this sequence number
        #[arg(long, default_value_t = 0)]
        since: u64,
    },
    /// Follow new events as JSONL
    Watch {
        target: Option<String>,
        /// Replay events after this sequence number first
        #[arg(long)]
        since: Option<u64>,
    },
    /// Open the browser panel, reusing this workspace's server if one runs
    Open {
        prefix: Option<String>,
        #[arg(long, default_value_t = DEFAULT_PORT)]
        port: u16,
    },
    /// Install the latest release over this binary and refresh the skill
    #[command(visible_alias = "upgrade")]
    Update {
        /// Reinstall even if this version is the latest
        #[arg(long)]
        force: bool,
    },
    /// Run the browser panel server without opening a browser
    Serve {
        /// 0 picks any free port
        #[arg(long, default_value_t = DEFAULT_PORT)]
        port: u16,
    },
}

// ---------------------------------------------------------------- Model

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Event {
    seq: u64,
    at: String,
    actor: String,
    action: String,
    prefix: String,
    id: Option<String>,
    data: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Note {
    actor: String,
    at: String,
    text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Item {
    id: String,
    title: String,
    #[serde(rename = "type")]
    kind: String,
    assignee: Option<String>,
    status: String,
    detail: Option<String>,
    parent: Option<String>,
    depends_on: Vec<String>,
    options: Vec<String>,
    comments: Vec<Note>,
    response: Option<String>,
    resolution: Option<String>,
    created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct List {
    title: String,
    next_id: u64,
    archived: bool,
    items: BTreeMap<String, Item>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Store {
    version: u32,
    seq: u64,
    lists: BTreeMap<String, List>,
    history: Vec<Event>,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            version: 1,
            seq: 0,
            lists: BTreeMap::new(),
            history: vec![],
        }
    }
}

#[derive(Default)]
struct NewItem {
    title: String,
    kind: String,
    assignee: Option<String>,
    parent: Option<String>,
    depends_on: Vec<String>,
    options: Vec<String>,
    detail: Option<String>,
}

enum Change {
    Edit(String),
    Type(String),
    Assign(String),
    Comment(String),
    Respond(String),
    Done(Option<String>),
    Reopen,
    Remove,
    Parent(Option<String>),
    Depend(Vec<String>),
}

enum ListChange {
    Rename(String),
    Archive,
    Clear,
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn normalized(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// A trimmed, single-line value with no control characters.
fn line(what: &str, s: &str, max: usize) -> Result<String> {
    let s = s.trim();
    if s.is_empty() {
        bail!("{what} must not be empty")
    }
    if s.chars().count() > max {
        bail!("{what} is longer than {max} characters")
    }
    if s.chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        bail!("{what} must be a single line without control characters")
    }
    Ok(s.to_owned())
}

/// Free text that may span lines.
fn text(what: &str, s: &str) -> Result<String> {
    if s.trim().is_empty() {
        bail!("{what} must not be empty")
    }
    if s.chars().count() > MAX_TEXT {
        bail!("{what} is longer than {MAX_TEXT} characters")
    }
    if s.chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        bail!("{what} must not contain control characters")
    }
    Ok(s.to_owned())
}

fn prefix_of(id: &str) -> Result<&str> {
    id.rsplit_once('-')
        .map(|(p, _)| p)
        .ok_or_else(|| anyhow!("invalid item ID: {id}"))
}

fn unique(values: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    values
        .into_iter()
        .filter(|v| seen.insert(v.clone()))
        .collect()
}

impl Store {
    fn list(&self, p: &str) -> Result<&List> {
        self.lists
            .get(p)
            .ok_or_else(|| anyhow!("unknown list: {p}"))
    }

    fn item(&self, id: &str) -> Result<&Item> {
        self.list(prefix_of(id)?)?
            .items
            .get(id)
            .ok_or_else(|| anyhow!("unknown item: {id}"))
    }

    fn writable(&self, p: &str) -> Result<()> {
        if self.list(p)?.archived {
            bail!("list is archived: {p}")
        }
        Ok(())
    }

    fn event(&mut self, actor: &str, action: &str, p: &str, id: Option<&str>, data: Value) {
        self.seq += 1;
        self.history.push(Event {
            seq: self.seq,
            at: now(),
            actor: actor.into(),
            action: action.into(),
            prefix: p.into(),
            id: id.map(str::to_owned),
            data,
        });
    }

    fn init(&mut self, title: &str, actor: &str) -> Result<String> {
        let title = line("title", title, MAX_TITLE)?;
        let norm = normalized(&title);
        if let Some((p, _)) = self
            .lists
            .iter()
            .find(|(_, l)| normalized(&l.title) == norm)
        {
            return Ok(p.clone());
        }
        let hash = blake3::hash(norm.as_bytes()).to_hex().to_string();
        let p = (6..=hash.len())
            .map(|n| hash[..n].to_owned())
            .find(|p| !self.lists.contains_key(p))
            .ok_or_else(|| anyhow!("hash collision"))?;
        self.lists.insert(
            p.clone(),
            List {
                title: title.clone(),
                next_id: 1,
                archived: false,
                items: BTreeMap::new(),
            },
        );
        self.event(actor, "list.created", &p, None, json!({ "title": title }));
        Ok(p)
    }

    /// Check new direct relationship targets of `id` and reject cycles.
    fn validate_edges(&self, id: &str, targets: &[String], parent: bool) -> Result<()> {
        for target in targets {
            let item = self.item(target)?;
            if item.status == "removed" {
                bail!("relationship target was removed: {target}")
            }
            let p = prefix_of(target)?;
            if self.list(p)?.archived {
                bail!("relationship target is in an archived list: {target}")
            }
            if parent && p != prefix_of(id)? {
                bail!("a parent must be in the same list: {target}")
            }
        }
        let mut stack = targets.to_vec();
        let mut seen = BTreeSet::new();
        while let Some(next) = stack.pop() {
            if next == id {
                bail!("relationship cycle")
            }
            if !seen.insert(next.clone()) {
                continue;
            }
            if let Ok(item) = self.item(&next) {
                if parent {
                    stack.extend(item.parent.clone());
                } else {
                    stack.extend(item.depends_on.clone());
                }
            }
        }
        Ok(())
    }

    /// Dependencies that are not completed. Removed or missing ones stay blocking.
    fn blocked_by(&self, item: &Item) -> Vec<String> {
        item.depends_on
            .iter()
            .filter(|d| self.item(d).map_or(true, |x| x.status != "done"))
            .cloned()
            .collect()
    }

    fn blocked(&self, item: &Item) -> bool {
        item.status == "open" && !self.blocked_by(item).is_empty()
    }

    fn add(&mut self, p: &str, new: NewItem, actor: &str) -> Result<Item> {
        self.writable(p)?;
        let next = self.list(p)?.next_id;
        let id = format!("{p}-{next:04}");
        let options = new
            .options
            .iter()
            .map(|o| line("option", o, MAX_TITLE))
            .collect::<Result<Vec<_>>>()?;
        if options.len() > MAX_OPTIONS {
            bail!("more than {MAX_OPTIONS} options")
        }
        let depends_on = unique(new.depends_on);
        if depends_on.len() > MAX_DEPENDENCIES {
            bail!("more than {MAX_DEPENDENCIES} dependencies")
        }
        if let Some(parent) = &new.parent {
            self.validate_edges(&id, std::slice::from_ref(parent), true)?;
        }
        self.validate_edges(&id, &depends_on, false)?;
        let item = Item {
            id: id.clone(),
            title: line("title", &new.title, MAX_TITLE)?,
            kind: line("type", &new.kind, MAX_NAME)?,
            assignee: new
                .assignee
                .map(|a| line("assignee", &a, MAX_NAME))
                .transpose()?,
            status: "open".into(),
            detail: new.detail.map(|d| text("detail", &d)).transpose()?,
            parent: new.parent,
            depends_on,
            options: unique(options),
            comments: vec![],
            response: None,
            resolution: None,
            created_at: now(),
        };
        let list = self.lists.get_mut(p).context("unknown list")?;
        list.next_id += 1;
        list.items.insert(id.clone(), item.clone());
        self.event(actor, "item.added", p, Some(&id), json!(item));
        Ok(item)
    }

    fn mutate(&mut self, id: &str, actor: &str, change: Change) -> Result<Item> {
        let old = self.item(id)?;
        let p = prefix_of(id)?;
        self.writable(p)?;
        if old.status == "removed" {
            bail!("item was removed: {id}")
        }
        let done = old.status == "done";
        let mut item = old.clone();
        let (action, data) = match change {
            Change::Edit(title) => {
                item.title = line("title", &title, MAX_TITLE)?;
                ("item.edited", json!({ "title": item.title }))
            }
            Change::Type(kind) => {
                item.kind = line("type", &kind, MAX_NAME)?;
                ("item.typed", json!({ "type": item.kind }))
            }
            Change::Assign(assignee) => {
                item.assignee = Some(line("assignee", &assignee, MAX_NAME)?);
                ("item.assigned", json!({ "assignee": item.assignee }))
            }
            Change::Comment(comment) => {
                let comment = text("comment", &comment)?;
                item.comments.push(Note {
                    actor: actor.into(),
                    at: now(),
                    text: comment.clone(),
                });
                ("item.commented", json!({ "comment": comment }))
            }
            Change::Respond(response) => {
                if done {
                    bail!("item is already done; reopen it first: {id}")
                }
                item.response = Some(text("response", &response)?);
                ("item.responded", json!({ "response": item.response }))
            }
            Change::Done(resolution) => {
                if done {
                    bail!("item is already done: {id}")
                }
                item.status = "done".into();
                item.resolution = resolution
                    .filter(|r| !r.trim().is_empty())
                    .map(|r| text("resolution", &r))
                    .transpose()?;
                ("item.completed", json!({ "resolution": item.resolution }))
            }
            Change::Reopen => {
                if !done {
                    bail!("item is already open: {id}")
                }
                item.status = "open".into();
                item.resolution = None;
                item.response = None;
                ("item.reopened", json!({}))
            }
            Change::Remove => {
                item.status = "removed".into();
                ("item.removed", json!({}))
            }
            Change::Parent(parent) => {
                if let Some(parent) = &parent {
                    self.validate_edges(id, std::slice::from_ref(parent), true)?;
                }
                item.parent = parent;
                ("item.parented", json!({ "parent": item.parent }))
            }
            Change::Depend(dependencies) => {
                let dependencies = unique(dependencies);
                if dependencies.len() > MAX_DEPENDENCIES {
                    bail!("more than {MAX_DEPENDENCIES} dependencies")
                }
                self.validate_edges(id, &dependencies, false)?;
                item.depends_on = dependencies;
                (
                    "item.dependencies_changed",
                    json!({ "depends_on": item.depends_on }),
                )
            }
        };
        self.lists
            .get_mut(p)
            .context("unknown list")?
            .items
            .insert(id.into(), item.clone());
        self.event(actor, action, p, Some(id), data);
        Ok(item)
    }

    fn change_list(&mut self, p: &str, actor: &str, change: ListChange) -> Result<()> {
        self.writable(p)?;
        let (action, data) = match change {
            ListChange::Rename(title) => {
                let title = line("title", &title, MAX_TITLE)?;
                if self
                    .lists
                    .iter()
                    .any(|(k, l)| k != p && normalized(&l.title) == normalized(&title))
                {
                    bail!("another list has this title")
                }
                let list = self.lists.get_mut(p).context("unknown list")?;
                let from = std::mem::replace(&mut list.title, title.clone());
                ("list.renamed", json!({ "title": title, "from": from }))
            }
            ListChange::Archive => {
                self.lists.get_mut(p).context("unknown list")?.archived = true;
                ("list.archived", json!({}))
            }
            ListChange::Clear => {
                let list = self.lists.get_mut(p).context("unknown list")?;
                let mut removed = vec![];
                for item in list.items.values_mut() {
                    if item.status != "removed" {
                        item.status = "removed".into();
                        removed.push(item.id.clone());
                    }
                }
                ("list.cleared", json!({ "removed": removed }))
            }
        };
        self.event(actor, action, p, None, data);
        Ok(())
    }

    /// An item plus the relationship facts derived from the whole store.
    fn view(&self, item: &Item) -> Value {
        let mut value = json!(item);
        let related = |f: &dyn Fn(&Item) -> bool| -> Vec<&str> {
            self.lists
                .values()
                .flat_map(|l| l.items.values())
                .filter(|x| x.status != "removed" && f(x))
                .map(|x| x.id.as_str())
                .collect()
        };
        value["blocked"] = json!(self.blocked(item));
        value["blocked_by"] = json!(if item.status == "open" {
            self.blocked_by(item)
        } else {
            vec![]
        });
        value["blocks"] = json!(related(&|x| x.depends_on.contains(&item.id)));
        value["children"] = json!(related(&|x| x.parent.as_deref() == Some(&item.id)));
        value
    }

    /// `target` is a list prefix or an item ID; it must exist.
    fn check_target(&self, target: Option<&str>) -> Result<()> {
        if let Some(t) = target {
            if self.list(t).is_err() && self.item(t).is_err() {
                bail!("unknown list or item: {t}")
            }
        }
        Ok(())
    }

    fn events<'a>(
        &'a self,
        target: Option<&'a str>,
        since: u64,
        actor: Option<&'a str>,
    ) -> impl Iterator<Item = &'a Event> {
        self.history.iter().filter(move |e| {
            e.seq > since
                && target.is_none_or(|t| e.prefix == t || e.id.as_deref() == Some(t))
                && actor.is_none_or(|a| e.actor == a)
        })
    }
}

// ---------------------------------------------------------------- Storage

fn lock_path(path: &Path) -> Result<PathBuf> {
    let lock = path.with_extension("lock");
    if lock == path {
        bail!("the state file must not end in .lock")
    }
    Ok(lock)
}

fn load(path: &Path) -> Result<(Store, Vec<u8>)> {
    match fs::read(path) {
        Ok(bytes) => {
            let store: Store = serde_json::from_slice(&bytes)
                .with_context(|| format!("invalid check file: {}", path.display()))?;
            if store.version != 1 {
                bail!("unsupported schema version: {}", store.version)
            }
            Ok((store, bytes))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok((Store::default(), vec![])),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
    }
}

/// Take the advisory lock, giving up rather than hanging on a stuck process.
fn acquire(lock: &File, exclusive: bool, wait: Duration) -> Result<()> {
    let start = Instant::now();
    loop {
        let attempt = if exclusive {
            lock.try_lock()
        } else {
            lock.try_lock_shared()
        };
        match attempt {
            Ok(()) => return Ok(()),
            Err(TryLockError::WouldBlock) if start.elapsed() < wait => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(TryLockError::WouldBlock) => {
                bail!("timed out waiting for another process to release the lock")
            }
            Err(TryLockError::Error(e)) => return Err(e).context("cannot lock check file"),
        }
    }
}

/// Read under a shared lock. Never creates files.
fn read_bytes(path: &Path) -> Result<(Store, Vec<u8>)> {
    let lock = File::open(lock_path(path)?).ok();
    if let Some(lock) = &lock {
        acquire(lock, false, LOCK_WAIT)?;
    }
    load(path)
}

fn read(path: &Path) -> Result<Store> {
    Ok(read_bytes(path)?.0)
}

/// Rename `tmp` over `path`. Windows refuses while any process has `path` open,
/// even for a moment and without our lock, so try again for a while.
fn replace(mut tmp: tempfile::NamedTempFile, path: &Path) -> io::Result<()> {
    let start = Instant::now();
    loop {
        match tmp.persist(path) {
            Ok(_) => return Ok(()),
            Err(e)
                if cfg!(windows)
                    && e.error.kind() == io::ErrorKind::PermissionDenied
                    && start.elapsed() < LOCK_WAIT =>
            {
                tmp = e.file;
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(e.error),
        }
    }
}

/// Run `f` under the exclusive lock and atomically replace the file if it
/// recorded an event.
fn transaction<T>(path: &Path, f: impl FnOnce(&mut Store) -> Result<T>) -> Result<T> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let lock_path = lock_path(path)?;
    let lock = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .with_context(|| format!("cannot open lock file {}", lock_path.display()))?;
    acquire(&lock, true, LOCK_WAIT)?;
    let mut store = load(path)?.0;
    let before = store.seq;
    let result = f(&mut store)?;
    if store.seq == before {
        return Ok(result);
    }
    let mut tmp = tempfile::NamedTempFile::new_in(dir)
        .with_context(|| format!("cannot write in {}", dir.display()))?;
    serde_json::to_writer_pretty(&mut tmp, &store)?;
    tmp.write_all(b"\n")?;
    if let Ok(meta) = fs::metadata(path) {
        if meta.permissions().readonly() {
            bail!("check file is read-only: {}", path.display())
        }
        tmp.as_file().set_permissions(meta.permissions())?;
    }
    tmp.as_file().sync_all()?;
    replace(tmp, path).with_context(|| format!("cannot replace {}", path.display()))?;
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    Ok(result)
}

// ---------------------------------------------------------------- Output

fn emit(line: &str) -> Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{line}")?;
    out.flush()?;
    Ok(())
}

fn emit_json(value: &impl Serialize) -> Result<()> {
    emit(&serde_json::to_string(value)?)
}

fn summary(store: &Store, i: &Item) -> String {
    format!(
        "[{}] {} {} {}{}{}",
        if i.status == "done" { "x" } else { " " },
        i.id,
        i.kind,
        i.title,
        i.assignee
            .as_ref()
            .map_or(String::new(), |a| format!(" @{a}")),
        if store.blocked(i) { " (blocked)" } else { "" }
    )
}

fn matching<'a>(store: &'a Store, p: Option<&str>, f: &Filter) -> Result<Vec<&'a Item>> {
    if let Some(p) = p {
        store.list(p)?;
    }
    Ok(store
        .lists
        .iter()
        .filter(|(k, l)| p.map_or(!l.archived, |p| p == k.as_str()))
        .flat_map(|(_, l)| l.items.values())
        .filter(|i| {
            i.status != "removed"
                && (f.all || i.status == if f.done { "done" } else { "open" })
                && f.kind.as_ref().is_none_or(|k| *k == i.kind)
                && f.assignee
                    .as_ref()
                    .is_none_or(|a| Some(a) == i.assignee.as_ref())
                && (!f.ready || (i.status == "open" && !store.blocked(i)))
                && (!f.blocked || store.blocked(i))
        })
        .collect())
}

fn tree_lines(store: &Store, items: &[&Item]) -> Vec<String> {
    let shown: BTreeSet<&str> = items.iter().map(|i| i.id.as_str()).collect();
    let mut children = BTreeMap::<&str, Vec<&Item>>::new();
    let mut stack = vec![];
    for item in items {
        match item.parent.as_deref().filter(|p| shown.contains(p)) {
            Some(parent) => children.entry(parent).or_default().push(item),
            None => stack.push((*item, 0)),
        }
    }
    stack.reverse();
    let mut lines = vec![];
    let mut seen = BTreeSet::new();
    while let Some((item, depth)) = stack.pop() {
        if !seen.insert(item.id.as_str()) {
            continue;
        }
        lines.push(format!("{}{}", "  ".repeat(depth), summary(store, item)));
        for child in children.get(item.id.as_str()).into_iter().flatten().rev() {
            stack.push((child, depth + 1));
        }
    }
    lines
}

fn print_list(store: &Store, items: &[&Item], filter: &Filter, as_json: bool) -> Result<()> {
    if as_json {
        return emit_json(&items.iter().map(|i| store.view(i)).collect::<Vec<_>>());
    }
    if filter.tree {
        for row in tree_lines(store, items) {
            emit(&row)?;
        }
    } else if let Some(group) = filter.group_by {
        let mut groups = BTreeMap::<&str, Vec<&Item>>::new();
        for item in items {
            let key = match group {
                Group::Type => item.kind.as_str(),
                Group::Assignee => item.assignee.as_deref().unwrap_or("unassigned"),
            };
            groups.entry(key).or_default().push(item);
        }
        for (name, members) in groups {
            emit(&format!("{name}:"))?;
            for item in members {
                emit(&format!("  {}", summary(store, item)))?;
            }
        }
    } else {
        for item in items {
            emit(&summary(store, item))?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- Watch

/// Resolves on Ctrl-C, and on SIGTERM where available.
async fn interrupted() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

async fn watch(
    path: PathBuf,
    target: Option<String>,
    actor: Option<String>,
    since: Option<u64>,
) -> Result<()> {
    let stop = interrupted();
    tokio::pin!(stop);
    let first = read(&path)?;
    first.check_target(target.as_deref())?;
    // `cursor` is the last event considered; `latest` detects a replaced file.
    let mut cursor = since.unwrap_or(first.seq);
    let mut latest = first.seq;
    let mut store = first;
    loop {
        if store.seq < latest {
            bail!("check file sequence moved backwards; restart the watcher")
        }
        latest = store.seq;
        for event in store.events(target.as_deref(), cursor, actor.as_deref()) {
            emit_json(event)?;
        }
        cursor = cursor.max(store.seq);
        tokio::select! {
            _ = &mut stop => return Ok(()),
            _ = tokio::time::sleep(POLL) => {}
        }
        let next = path.clone();
        store = tokio::select! {
            _ = &mut stop => return Ok(()),
            store = tokio::task::spawn_blocking(move || read(&next)) => store??,
        };
    }
}

// ---------------------------------------------------------------- Web

#[derive(Clone)]
struct Web {
    path: PathBuf,
    port: u16,
    workspace: String,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum WebAction {
    Add {
        prefix: String,
        title: String,
        #[serde(rename = "type")]
        kind: String,
        assignee: Option<String>,
        detail: Option<String>,
    },
    Comment {
        id: String,
        text: String,
    },
    Respond {
        id: String,
        text: String,
    },
    Done {
        id: String,
        text: Option<String>,
    },
    Reopen {
        id: String,
    },
}

/// Identifies the workspace a server belongs to, so `open` can reuse it.
fn workspace_id(path: &Path) -> String {
    blake3::hash(path.as_os_str().as_encoded_bytes())
        .to_hex()
        .to_string()
}

fn allowed_host(host: &str, port: u16) -> bool {
    ["localhost", "127.0.0.1", "[::1]"]
        .iter()
        .any(|name| host.eq_ignore_ascii_case(&format!("{name}:{port}")))
}

fn failure(status: StatusCode, message: impl ToString) -> Response {
    (status, Json(json!({ "error": message.to_string() }))).into_response()
}

fn forbidden(request: &Request, port: u16) -> Option<&'static str> {
    let value = |name| {
        request
            .headers()
            .get(name)
            .and_then(|v: &HeaderValue| v.to_str().ok())
    };
    let Some(host) = value(header::HOST).filter(|h| allowed_host(h, port)) else {
        return Some("invalid host");
    };
    let same_origin =
        || value(header::ORIGIN).is_some_and(|o| o.eq_ignore_ascii_case(&format!("http://{host}")));
    (!request.method().is_safe() && !same_origin()).then_some("invalid origin")
}

/// Reject foreign Host headers (DNS rebinding) and cross-origin writes, and set
/// security headers on every response.
async fn guard(State(web): State<Web>, request: Request, next: Next) -> Response {
    // Borrow the request only here: its body must not be held across `await`.
    let rejection = forbidden(&request, web.port);
    let mut response = match rejection {
        Some(reason) => failure(StatusCode::FORBIDDEN, reason),
        None => next.run(request).await,
    };
    let headers = response.headers_mut();
    for (name, value) in [
        (
            "content-security-policy",
            "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; \
             img-src data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        ),
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "no-referrer"),
        ("cross-origin-resource-policy", "same-origin"),
        ("cache-control", "no-store"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

async fn identity(State(web): State<Web>) -> Response {
    Json(json!({ "app": "check", "workspace": web.workspace })).into_response()
}

async fn snapshot(State(web): State<Web>, headers: HeaderMap) -> Response {
    let path = web.path.clone();
    match tokio::task::spawn_blocking(move || read_bytes(&path)).await {
        Ok(Ok((store, bytes))) => {
            let mut hasher = blake3::Hasher::new();
            hasher.update(web.workspace.as_bytes()).update(&bytes);
            let tag = format!("\"{}\"", hasher.finalize().to_hex());
            if headers
                .get(header::IF_NONE_MATCH)
                .is_some_and(|v| v.as_bytes() == tag.as_bytes())
            {
                return (StatusCode::NOT_MODIFIED, [(header::ETAG, tag)]).into_response();
            }
            let mut body = json!(store);
            body["workspace"] = json!(web.workspace);
            ([(header::ETAG, tag)], Json(body)).into_response()
        }
        Ok(Err(e)) => failure(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")),
        Err(e) => failure(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

fn apply(store: &mut Store, action: WebAction) -> Result<Item> {
    const ACTOR: &str = "user";
    match action {
        WebAction::Add {
            prefix,
            title,
            kind,
            assignee,
            detail,
        } => store.add(
            &prefix,
            NewItem {
                title,
                kind,
                assignee,
                detail,
                ..Default::default()
            },
            ACTOR,
        ),
        WebAction::Comment { id, text } => store.mutate(&id, ACTOR, Change::Comment(text)),
        WebAction::Respond { id, text } => store.mutate(&id, ACTOR, Change::Respond(text)),
        WebAction::Done { id, text } => store.mutate(&id, ACTOR, Change::Done(text)),
        WebAction::Reopen { id } => store.mutate(&id, ACTOR, Change::Reopen),
    }
}

async fn web_action(
    State(web): State<Web>,
    headers: HeaderMap,
    Json(action): Json<WebAction>,
) -> Response {
    if headers
        .get(WORKSPACE_HEADER)
        .is_some_and(|v| v.as_bytes() != web.workspace.as_bytes())
    {
        return failure(
            StatusCode::CONFLICT,
            "this server now serves another workspace; reload the page",
        );
    }
    let path = web.path.clone();
    let result =
        tokio::task::spawn_blocking(move || transaction(&path, |s| apply(s, action))).await;
    match result {
        Ok(Ok(item)) => Json(item).into_response(),
        Ok(Err(e)) => failure(StatusCode::BAD_REQUEST, format!("{e:#}")),
        Err(e) => failure(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn page() -> Html<&'static str> {
    Html(include_str!("index.html"))
}

async fn script() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("app.js"),
    )
}

async fn style() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        include_str!("style.css"),
    )
}

fn router(web: Web) -> Router {
    Router::new()
        .route("/", get(page))
        .route("/{prefix}", get(page))
        .route("/app.js", get(script))
        .route("/style.css", get(style))
        .route("/api/identity", get(identity))
        .route("/api/state", get(snapshot))
        .route("/api/action", post(web_action))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(middleware::from_fn_with_state(web.clone(), guard))
        .with_state(web)
}

/// Bind loopback only. `[::1]` is taken too, so that no other process can
/// answer for `localhost` on the same port.
async fn bind(port: u16) -> io::Result<(Vec<TcpListener>, u16)> {
    // A free IPv4 port may be taken on IPv6, so "any port" gets a few tries.
    for _ in 0..if port == 0 { 8 } else { 0 } {
        if let Ok(bound) = bind_once(0).await {
            return Ok(bound);
        }
    }
    bind_once(port).await
}

async fn bind_once(port: u16) -> io::Result<(Vec<TcpListener>, u16)> {
    let v4 = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
    let port = v4.local_addr()?.port();
    let mut listeners = vec![v4];
    match TcpListener::bind((Ipv6Addr::LOCALHOST, port)).await {
        Ok(v6) => listeners.push(v6),
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => return Err(e),
        Err(_) => {} // no IPv6 loopback on this machine
    }
    Ok((listeners, port))
}

/// Does a Check server for this workspace answer on `port`?
fn serves(port: u16, workspace: &str) -> bool {
    let probe = || -> io::Result<String> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let timeout = Duration::from_millis(300);
        let mut stream = TcpStream::connect_timeout(&address, timeout)?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        write!(
            stream,
            "GET /api/identity HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
        )?;
        let mut response = String::new();
        stream.take(4096).read_to_string(&mut response)?;
        Ok(response)
    };
    probe().is_ok_and(|r| r.contains(&format!("\"workspace\":\"{workspace}\"")))
}

fn launch(url: &str) {
    eprintln!("{url}");
    if std::env::var_os("CHECK_NO_BROWSER").is_some() {
        return;
    }
    if let Err(e) = open::that_detached(url) {
        eprintln!("could not open a browser ({e}); open the URL above");
    }
}

async fn serve(path: PathBuf, port: u16, open: Option<Option<String>>) -> Result<()> {
    let workspace = workspace_id(&path);
    let page = open.clone().flatten().unwrap_or_default();
    let ports: Vec<u16> = match (&open, port) {
        (Some(_), 1..) => (port..=port.saturating_add(PORT_SPAN - 1)).collect(),
        _ => vec![port],
    };
    if open.is_some() {
        if let Some(found) = ports.iter().find(|p| serves(**p, &workspace)) {
            launch(&format!("http://localhost:{found}/{page}"));
            return Ok(());
        }
    }
    let mut bound = None;
    for candidate in &ports {
        match bind(*candidate).await {
            Ok(b) => {
                bound = Some(b);
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::AddrInUse && open.is_some() => {}
            Err(e) => return Err(e).with_context(|| format!("cannot listen on port {candidate}")),
        }
    }
    // A server outside the searched range could never be found again.
    let (listeners, port) = bound.with_context(|| {
        format!("cannot listen: ports from {port} are all busy; choose another with --port")
    })?;
    // Install signal handlers before announcing readiness.
    let (stop, stopped) = tokio::sync::watch::channel(false);
    tokio::spawn(async move {
        interrupted().await;
        let _ = stop.send(true);
    });
    let app = router(Web {
        path,
        port,
        workspace,
    });
    let mut servers = tokio::task::JoinSet::new();
    for listener in listeners {
        let app = app.clone();
        let mut stopped = stopped.clone();
        servers.spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = stopped.wait_for(|s| *s).await;
                })
                .await
        });
    }
    tokio::task::yield_now().await;
    let url = format!("http://localhost:{port}/{page}");
    if open.is_some() {
        launch(&url);
    } else {
        eprintln!("{url}");
    }
    let mut stopped = stopped.clone();
    let _ = stopped.wait_for(|s| *s).await;
    // Do not let an idle or stalled connection delay shutdown.
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        while servers.join_next().await.is_some() {}
    })
    .await;
    Ok(())
}

// ---------------------------------------------------------------- Update

/// The installers write exactly this file, so only it can be updated.
fn installed_name(name: &std::ffi::OsStr) -> bool {
    if cfg!(windows) {
        name.eq_ignore_ascii_case("check.exe")
    } else {
        name == "check"
    }
}

/// Run the install script that ships with this version, aimed at the folder
/// that holds the running binary.
fn update(force: bool) -> Result<()> {
    let exe = std::env::current_exe().context("cannot find the running binary")?;
    // Replace the real file, not a link that points to it.
    #[cfg(unix)]
    let exe = fs::canonicalize(exe).context("cannot resolve the running binary")?;
    if !exe.file_name().is_some_and(installed_name) {
        bail!("cannot update a renamed binary: {}", exe.display())
    }
    let dir = exe.parent().context("the binary has no folder")?;

    #[cfg(windows)]
    let (shell, args, script) = (
        "powershell",
        &[
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            "[Console]::In.ReadToEnd() | Invoke-Expression",
        ][..],
        include_str!("../install.ps1"),
    );
    #[cfg(not(windows))]
    let (shell, args, script): (&str, &[&str], &str) = ("sh", &[], include_str!("../install.sh"));

    let mut command = std::process::Command::new(shell);
    command
        .args(args)
        .stdin(std::process::Stdio::piped())
        .env("CHECK_INSTALL_DIR", dir)
        .env("CHECK_AGENT_NOTE", "no")
        .env("CHECK_NO_PATH", "1")
        .env_remove("CHECK_VERSION")
        .env_remove("CHECK_CURRENT_VERSION");
    if !force {
        command.env(
            "CHECK_CURRENT_VERSION",
            concat!("v", env!("CARGO_PKG_VERSION")),
        );
    }
    // PowerShell 7 module paths break Windows PowerShell when inherited.
    #[cfg(windows)]
    command.env_remove("PSModulePath");
    let mut child = command
        .spawn()
        .with_context(|| format!("cannot run {shell}"))?;
    child
        .stdin
        .take()
        .context("no input pipe")?
        .write_all(script.as_bytes())?;
    if !child.wait()?.success() {
        bail!("update failed")
    }
    Ok(())
}

// ---------------------------------------------------------------- Main

async fn run(cli: Cli) -> Result<()> {
    let Cli {
        file,
        actor,
        json: as_json,
        command,
    } = cli;
    let path = std::path::absolute(file)?;
    // Follow a symlinked state file instead of replacing the link.
    let path = fs::canonicalize(&path).unwrap_or_else(|_| {
        match (path.parent().map(fs::canonicalize), path.file_name()) {
            (Some(Ok(dir)), Some(name)) => dir.join(name),
            _ => path.clone(),
        }
    });
    let actor_filter = actor.clone();
    let actor = line("actor", actor.as_deref().unwrap_or("agent"), MAX_NAME)?;

    let change = |id: String, change: Change| -> Result<()> {
        let item = transaction(&path, |s| s.mutate(&id, &actor, change))?;
        if as_json {
            emit_json(&item)
        } else {
            emit(&format!("[{}] {}", item.id, item.title))
        }
    };
    let change_list = |prefix: String, change: ListChange| -> Result<()> {
        transaction(&path, |s| s.change_list(&prefix, &actor, change))?;
        if as_json {
            emit_json(&json!({ "prefix": prefix }))?;
        }
        Ok(())
    };

    match command {
        Command::Init { title } => {
            let prefix = transaction(&path, |s| s.init(&title, &actor))?;
            if as_json {
                emit_json(&json!({ "prefix": prefix }))?
            } else {
                emit(&prefix)?
            }
        }
        Command::Add {
            prefix,
            title,
            kind,
            assignee,
            parent,
            depends_on,
            mut options,
            option,
            detail,
        } => {
            options.extend(option);
            let new = NewItem {
                title,
                kind,
                assignee,
                parent,
                depends_on,
                options,
                detail,
            };
            let item = transaction(&path, |s| s.add(&prefix, new, &actor))?;
            if as_json {
                emit_json(&item)?
            } else {
                emit(&format!("[{}] {}", item.id, item.title))?
            }
        }
        Command::Lists => {
            let store = read(&path)?;
            if as_json {
                emit_json(&store.lists)?
            } else {
                for (p, l) in &store.lists {
                    let live = l.items.values().filter(|i| i.status != "removed").count();
                    let done = l.items.values().filter(|i| i.status == "done").count();
                    let archived = if l.archived { " (archived)" } else { "" };
                    emit(&format!("{p} {done}/{live} {}{archived}", l.title))?;
                }
            }
        }
        Command::List { prefix, filter } => {
            let store = read(&path)?;
            let items = matching(&store, prefix.as_deref(), &filter)?;
            print_list(&store, &items, &filter, as_json)?
        }
        Command::Show { id } => {
            let store = read(&path)?;
            let view = store.view(store.item(&id)?);
            emit(&if as_json {
                serde_json::to_string(&view)?
            } else {
                serde_json::to_string_pretty(&view)?
            })?
        }
        Command::Types { prefix } => {
            let store = read(&path)?;
            let all = Filter {
                all: true,
                ..Default::default()
            };
            let mut counts = BTreeMap::<&str, (usize, usize)>::new();
            for item in matching(&store, prefix.as_deref(), &all)? {
                let count = counts.entry(&item.kind).or_default();
                if item.status == "done" {
                    count.1 += 1
                } else {
                    count.0 += 1
                }
            }
            if as_json {
                let counts: BTreeMap<_, _> = counts
                    .into_iter()
                    .map(|(k, (open, done))| (k, json!({ "open": open, "done": done })))
                    .collect();
                emit_json(&counts)?
            } else {
                for (kind, (open, done)) in counts {
                    emit(&format!("{kind} {open} open {done} done"))?;
                }
            }
        }
        Command::History { target, since } => {
            let store = read(&path)?;
            store.check_target(target.as_deref())?;
            for event in store.events(target.as_deref(), since, actor_filter.as_deref()) {
                emit_json(event)?;
            }
        }
        Command::Watch { target, since } => {
            watch(path.clone(), target, actor_filter, since).await?
        }
        Command::Open { prefix, port } => {
            if let Some(p) = &prefix {
                read(&path)?.list(p)?;
            }
            serve(path.clone(), port, Some(prefix)).await?
        }
        Command::Serve { port } => serve(path.clone(), port, None).await?,
        Command::Update { force } => update(force)?,
        Command::Edit { id, title } => change(id, Change::Edit(title))?,
        Command::Done { id, resolution } => change(id, Change::Done(resolution))?,
        Command::Reopen { id } => change(id, Change::Reopen)?,
        Command::Comment { id, text } => change(id, Change::Comment(text))?,
        Command::Respond { id, response } => change(id, Change::Respond(response))?,
        Command::Assign { id, assignee } => change(id, Change::Assign(assignee))?,
        Command::Type { id, kind } => change(id, Change::Type(kind))?,
        Command::Parent { id, parent, .. } => change(id, Change::Parent(parent))?,
        Command::Depend {
            id, dependencies, ..
        } => change(id, Change::Depend(dependencies))?,
        Command::Remove { id } => change(id, Change::Remove)?,
        Command::Clear { prefix } => change_list(prefix, ListChange::Clear)?,
        Command::Archive { prefix } => change_list(prefix, ListChange::Archive)?,
        Command::Rename { prefix, title } => change_list(prefix, ListChange::Rename(title))?,
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    let cli = Cli::parse();
    let result = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("cannot start the async runtime")
        .and_then(|runtime| {
            let result = runtime.block_on(run(cli));
            // Do not wait for a request that is still waiting on the lock.
            runtime.shutdown_timeout(Duration::from_millis(500));
            result
        });
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        // A reader that went away (`check list | head`) is not a failure.
        Err(e)
            if e.downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe) =>
        {
            std::process::ExitCode::SUCCESS
        }
        Err(e) => {
            let _ = writeln!(io::stderr(), "error: {e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(title: &str) -> NewItem {
        NewItem {
            title: title.into(),
            kind: "followup".into(),
            ..Default::default()
        }
    }

    fn setup() -> (Store, String) {
        let mut s = Store::default();
        let p = s.init("Test list", "agent").unwrap();
        (s, p)
    }

    fn done(s: &mut Store, id: &str) {
        s.mutate(id, "agent", Change::Done(None)).unwrap();
    }

    #[test]
    fn init_is_deterministic_and_idempotent() {
        let (mut s, p) = setup();
        assert_eq!(p, s.init(" TEST   LIST ", "user").unwrap());
        assert_eq!(s.seq, 1);
        assert_eq!(p, setup().1);
        assert_eq!(p.len(), 6);
    }

    #[test]
    fn prefix_collision_extends_the_prefix() {
        let (mut s, p) = setup();
        // A renamed list keeps the prefix that its old title hashes to.
        s.change_list(&p, "user", ListChange::Rename("Other".into()))
            .unwrap();
        let q = s.init("Test list", "agent").unwrap();
        assert_eq!(q.len(), 7);
        assert!(q.starts_with(&p));
    }

    #[test]
    fn ids_are_never_reused() {
        let (mut s, p) = setup();
        let a = s.add(&p, item("a"), "agent").unwrap();
        s.change_list(&p, "user", ListChange::Clear).unwrap();
        let b = s.add(&p, item("b"), "agent").unwrap();
        assert!(a.id.ends_with("0001"));
        assert!(b.id.ends_with("0002"));
        assert_eq!(s.item(&a.id).unwrap().status, "removed");
    }

    #[test]
    fn rename_keeps_prefix() {
        let (mut s, p) = setup();
        s.change_list(&p, "user", ListChange::Rename("New".into()))
            .unwrap();
        assert_eq!(s.init("new", "agent").unwrap(), p);
        let other = s.init("Third", "agent").unwrap();
        assert!(s
            .change_list(&other, "user", ListChange::Rename("NEW".into()))
            .is_err());
    }

    #[test]
    fn responding_is_not_completing() {
        let (mut s, p) = setup();
        let a = s.add(&p, item("a"), "agent").unwrap();
        s.mutate(&a.id, "user", Change::Respond("yes".into()))
            .unwrap();
        assert_eq!(s.item(&a.id).unwrap().status, "open");
        done(&mut s, &a.id);
        assert!(s
            .mutate(&a.id, "user", Change::Respond("late".into()))
            .is_err());
        assert!(s.mutate(&a.id, "user", Change::Done(None)).is_err());
        s.mutate(&a.id, "user", Change::Reopen).unwrap();
        assert!(s.item(&a.id).unwrap().response.is_none());
        assert!(s.mutate(&a.id, "user", Change::Reopen).is_err());
    }

    #[test]
    fn dependencies_block_and_reject_cycles() {
        let (mut s, p) = setup();
        let a = s.add(&p, item("a"), "agent").unwrap();
        let mut b = item("b");
        b.depends_on = vec![a.id.clone(), a.id.clone()];
        let b = s.add(&p, b, "agent").unwrap();
        assert_eq!(b.depends_on.len(), 1);
        assert!(s.blocked(&b));
        assert!(s
            .mutate(&a.id, "agent", Change::Depend(vec![b.id.clone()]))
            .is_err());
        assert!(s
            .mutate(&a.id, "agent", Change::Depend(vec![a.id.clone()]))
            .is_err());
        done(&mut s, &a.id);
        assert!(!s.blocked(&b));
        s.mutate(&a.id, "agent", Change::Remove).unwrap();
        assert!(s.blocked(&b));
        // A removed transitive dependency does not stop new edges.
        let mut c = item("c");
        c.depends_on = vec![b.id.clone()];
        s.add(&p, c, "agent").unwrap();
        let mut d = item("d");
        d.depends_on = vec![a.id.clone()];
        assert!(s.add(&p, d, "agent").is_err());
    }

    #[test]
    fn cross_list_dependencies_and_archives() {
        let (mut s, p) = setup();
        let q = s.init("Other", "agent").unwrap();
        let a = s.add(&q, item("a"), "agent").unwrap();
        let mut b = item("b");
        b.depends_on = vec![a.id.clone()];
        let b = s.add(&p, b, "agent").unwrap();
        assert_eq!(s.view(s.item(&a.id).unwrap())["blocks"][0], b.id);
        s.change_list(&q, "user", ListChange::Archive).unwrap();
        assert!(s.blocked(&b), "an open archived item still blocks");
        let mut c = item("c");
        c.depends_on = vec![a.id.clone()];
        assert!(s.add(&p, c, "agent").is_err());
        let mut child = item("child");
        child.parent = Some(a.id);
        assert!(s.add(&p, child, "agent").is_err());
    }

    #[test]
    fn archived_lists_are_read_only() {
        let (mut s, p) = setup();
        let a = s.add(&p, item("a"), "agent").unwrap();
        s.change_list(&p, "user", ListChange::Archive).unwrap();
        let seq = s.seq;
        assert!(s.add(&p, item("b"), "agent").is_err());
        assert!(s.mutate(&a.id, "agent", Change::Done(None)).is_err());
        assert!(s.change_list(&p, "agent", ListChange::Clear).is_err());
        assert_eq!(s.seq, seq);
        assert_eq!(s.events(Some(&p), 0, None).count(), 3);
    }

    #[test]
    fn parents_reject_cycles_and_do_not_block() {
        let (mut s, p) = setup();
        let a = s.add(&p, item("a"), "agent").unwrap();
        let mut b = item("b");
        b.parent = Some(a.id.clone());
        let b = s.add(&p, b, "agent").unwrap();
        assert!(s
            .mutate(&a.id, "agent", Change::Parent(Some(b.id.clone())))
            .is_err());
        assert!(!s.blocked(&b));
        done(&mut s, &a.id);
        assert_eq!(s.item(&b.id).unwrap().status, "open", "no cascade");
    }

    #[test]
    fn filters_and_tree() {
        let (mut s, p) = setup();
        let mut a = item("a");
        a.kind = "banana".into();
        let a = s.add(&p, a, "agent").unwrap();
        let mut b = item("b");
        b.parent = Some(a.id.clone());
        s.add(&p, b, "agent").unwrap();
        let filter = Filter {
            kind: Some("banana".into()),
            ..Default::default()
        };
        assert_eq!(matching(&s, Some(&p), &filter).unwrap().len(), 1);
        let rows = tree_lines(&s, &matching(&s, None, &Filter::default()).unwrap());
        assert!(rows[0].starts_with('['));
        assert!(rows[1].starts_with("  ["));
    }

    #[test]
    fn history_filters() {
        let (mut s, p) = setup();
        let a = s.add(&p, item("a"), "agent").unwrap();
        s.mutate(&a.id, "user", Change::Comment("hi".into()))
            .unwrap();
        assert_eq!(s.events(Some(&p), 1, Some("user")).next().unwrap().seq, 3);
        assert_eq!(s.events(Some(&a.id), 0, None).count(), 2);
    }

    #[test]
    fn input_is_validated_and_bounded() {
        let (mut s, p) = setup();
        for title in ["", "   ", "two\nlines", "esc\u{1b}[2J"] {
            assert!(s.add(&p, item(title), "agent").is_err(), "{title:?}");
        }
        assert!(s
            .add(&p, item(&"x".repeat(MAX_TITLE + 1)), "agent")
            .is_err());
        let a = s.add(&p, item(&"é".repeat(MAX_TITLE)), "agent").unwrap();
        s.mutate(
            &a.id,
            "user",
            Change::Comment("line one\nline two 🎉".into()),
        )
        .unwrap();
        assert!(s
            .mutate(&a.id, "user", Change::Comment("x".repeat(MAX_TEXT + 1)))
            .is_err());
        assert!(s
            .mutate(&a.id, "user", Change::Respond("\0".into()))
            .is_err());
        assert_eq!(s.list(&p).unwrap().next_id, 2);
    }

    #[test]
    fn failed_transactions_leave_the_file_alone() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join(".check.json");
        transaction(&path, |s| s.init("a", "agent")).unwrap();
        let before = fs::read(&path).unwrap();
        let result: Result<()> = transaction(&path, |s| {
            s.init("b", "agent")?;
            bail!("failure")
        });
        assert!(result.is_err());
        assert_eq!(before, fs::read(&path).unwrap());
    }

    #[test]
    fn no_event_means_no_write() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join(".check.json");
        transaction(&path, |s| s.init("a", "agent")).unwrap();
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        transaction(&path, |s| s.init("A", "agent")).unwrap();
        assert_eq!(modified, fs::metadata(&path).unwrap().modified().unwrap());
    }

    #[test]
    fn concurrent_writers_lose_nothing() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join(".check.json");
        let p = transaction(&path, |s| s.init("a", "agent")).unwrap();
        std::thread::scope(|scope| {
            for n in 0..32 {
                let (path, p) = (&path, &p);
                scope.spawn(move || {
                    transaction(path, |s| s.add(p, item(&n.to_string()), "agent")).unwrap();
                    read(path).unwrap();
                });
            }
        });
        let s = read(&path).unwrap();
        assert_eq!(s.list(&p).unwrap().items.len(), 32);
        assert_eq!(s.seq, 33);
        assert!(s.history.iter().map(|e| e.seq).eq(1..=33));
    }

    #[test]
    fn corrupt_or_future_files_are_not_overwritten() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join(".check.json");
        for content in [
            "bad",
            "",
            r#"{"version":2,"seq":0,"lists":{},"history":[]}"#,
        ] {
            fs::write(&path, content).unwrap();
            assert!(transaction(&path, |s| s.init("a", "agent")).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), content);
        }
    }

    #[test]
    fn filesystem_errors_are_reported() {
        let d = tempfile::tempdir().unwrap();
        assert!(transaction(&d.path().join("no/such/.check.json"), |s| s.init("a", "x")).is_err());
        assert!(transaction(d.path(), |s| s.init("a", "x")).is_err());
        assert!(transaction(&d.path().join("a.lock"), |s| s.init("a", "x")).is_err());
        assert!(read(&d.path().join("missing.json"))
            .unwrap()
            .lists
            .is_empty());
        assert!(!d.path().join("missing.lock").exists());
    }

    #[test]
    fn a_held_lock_times_out() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("lock");
        let holder = File::create(&path).unwrap();
        holder.lock().unwrap();
        let waiter = File::open(&path).unwrap();
        for exclusive in [true, false] {
            let error = acquire(&waiter, exclusive, Duration::from_millis(50)).unwrap_err();
            assert!(error.to_string().contains("timed out"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn workspace_identity_is_lossless() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        let id = |b: &[u8]| workspace_id(Path::new(OsStr::from_bytes(b)));
        assert_ne!(id(b"/w/\xff/.check.json"), id(b"/w/\xfe/.check.json"));
    }

    #[cfg(windows)]
    #[test]
    fn replacing_waits_for_a_reader_to_close() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join(".check.json");
        transaction(&path, |s| s.init("a", "agent")).unwrap();
        // A normal open allows replacing. Share only read and write, as some
        // scanners and editors do, to block it.
        use std::os::windows::fs::OpenOptionsExt;
        let reader = OpenOptions::new()
            .read(true)
            .share_mode(0x1 | 0x2)
            .open(&path)
            .unwrap();
        let other = d.path().join("other");
        fs::write(&other, "x").unwrap();
        assert!(fs::rename(&other, &path).is_err(), "the reader must block");
        let closer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(reader);
        });
        transaction(&path, |s| s.init("b", "agent")).unwrap();
        closer.join().unwrap();
        assert_eq!(read(&path).unwrap().lists.len(), 2);
    }

    #[test]
    fn only_the_installed_name_can_be_updated() {
        let ok = |n: &str| installed_name(std::ffi::OsStr::new(n));
        assert!(ok(if cfg!(windows) { "Check.EXE" } else { "check" }));
        for name in ["check.old", "check-dev", "checker"] {
            assert!(!ok(name), "{name}");
        }
    }

    #[test]
    fn hosts_are_exact() {
        assert!(allowed_host("localhost:7345", 7345));
        assert!(allowed_host("127.0.0.1:7345", 7345));
        assert!(allowed_host("[::1]:7345", 7345));
        for host in [
            "evil.example:7345",
            "localhost:1",
            "localhost",
            "localhost.evil.example:7345",
            "127.0.0.1.nip.io:7345",
        ] {
            assert!(!allowed_host(host, 7345), "{host}");
        }
    }
}
