"use strict";
// All store content is inserted with textContent; never build HTML from it.

const $ = (id) => document.getElementById(id);
// A malformed escape in the address is just an unknown list.
let prefix = location.pathname.slice(1);
try { prefix = decodeURIComponent(prefix); } catch { /* keep the raw text */ }
const cards = new Map(); // item ID -> card, kept so inputs survive updates
const expanded = new Map(); // item ID -> the user's open/closed choice
// Items that have waited for the user on this page. They stay put once answered,
// so that nothing moves from under the pointer.
const held = new Set();
let state = null;
let etag = null;
let refreshing = false;
let again = false;
let actionError = "";
let loadError = "";

function el(tag, props = {}, ...children) {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children.filter((c) => c !== null && c !== undefined));
  return node;
}

// Workspaces can share item IDs and, over time, a port.
let workspace = "";
const storageKey = (id) => `check-draft:${workspace}:${id}`;
function saveDraft(id, value) {
  try {
    if (value) sessionStorage.setItem(storageKey(id), value);
    else sessionStorage.removeItem(storageKey(id));
  } catch { /* storage may be unavailable */ }
}
function loadDraft(id) {
  try { return sessionStorage.getItem(storageKey(id)) || ""; } catch { return ""; }
}

function showError() {
  const message = loadError || actionError;
  $("error").textContent = message;
  $("error").hidden = !message;
}

async function send(body) {
  actionError = "";
  try {
    const response = await fetch("/api/action", {
      method: "POST",
      headers: { "Content-Type": "application/json", "X-Check-Workspace": workspace },
      body: JSON.stringify(body),
    });
    const text = await response.text();
    let result = null;
    try { result = JSON.parse(text); } catch { /* plain-text rejection */ }
    if (!response.ok) throw new Error(result?.error || text || response.statusText);
    return true;
  } catch (error) {
    actionError = `Not saved: ${error.message}`;
    return false;
  } finally {
    showError();
    await refresh();
  }
}

function findItem(id) {
  const list = state.lists[id.slice(0, id.lastIndexOf("-"))];
  return list?.items[id];
}

function related(ids) {
  return ids.map((id) => {
    const item = findItem(id);
    const status = item ? (item.status === "open" ? "open" : item.status) : "missing";
    const link = el("a", { href: `/${id.slice(0, id.lastIndexOf("-"))}#${id}`, textContent: item ? `${item.title} (${status})` : `${id} (${status})` });
    link.title = id;
    return el("div", {}, link);
  });
}

const isBlocked = (item) => item.status === "open" && item.depends_on.some((d) => findItem(d)?.status !== "done");

// Waiting on the human: open, unanswered, and either theirs or a question/approval nobody else owns.
const needsUser = (item) =>
  item.status === "open" && item.response === null &&
  (item.assignee === "user" || (!item.assignee && (item.type === "question" || item.type === "approval")));

function choices(item) {
  if (item.options.length) return item.options.map((o) => [o, o]);
  if (item.type === "approval") return [["Approve", "approved"], ["Reject", "rejected"]];
  if (item.type === "followup") return [["Do now", "do now"], ["Create issue", "create issue"], ["Defer", "defer"], ["Dismiss", "dismiss"]];
  return [];
}

function createCard(id) {
  const summary = el("summary");
  const info = el("div");
  const notice = el("p", { className: "notice", hidden: true });
  const options = el("div", { className: "actions options" });
  const input = el("textarea", { placeholder: "Answer or comment", maxLength: 20000, value: loadDraft(id) });
  input.setAttribute("aria-label", `Answer or comment for ${id}`);
  const actions = el("div", { className: "actions" });
  const details = el("details", {}, summary, el("div", { className: "body" }, info, notice, options, input, actions));
  const root = el("article", { id, className: "card" }, details);
  const card = { root, details, summary, info, notice, options, input, actions, signature: "" };
  input.oninput = () => {
    saveDraft(id, input.value);
    actions.querySelector(".respond")?.classList.toggle("primary", !!input.value.trim());
  };
  summary.onclick = () => expanded.set(id, !details.open);
  return card;
}

// One request per card at a time, so a double click cannot act twice.
async function act(card, body, usesDraft) {
  if (card.busy) return;
  card.busy = true;
  const buttons = card.root.querySelectorAll("button");
  buttons.forEach((b) => (b.disabled = true));
  const sent = card.input.value;
  if (await send(body) && usesDraft && card.input.value === sent) {
    card.input.value = "";
    saveDraft(card.root.id, "");
  }
  card.busy = false;
  card.root.querySelectorAll("button").forEach((b) => (b.disabled = false));
  if (state) render();
}

function updateCard(card, item, archived) {
  const id = item.id;
  const blocked = isBlocked(item);
  const waiting = !archived && needsUser(item);
  const children = Object.values(state.lists[prefix].items).filter((c) => c.parent === id && c.status !== "removed").map((c) => c.id);
  const relationStates = [item.parent, ...item.depends_on, ...children].filter(Boolean).map((r) => [findItem(r)?.title, findItem(r)?.status]);
  const signature = JSON.stringify([item, archived, blocked, waiting, children, relationStates]);
  const inPlace = held.has(id) && item.status === "open";
  const open = expanded.has(id) ? expanded.get(id) : waiting || inPlace || location.hash === `#${id}`;
  // Never close a card that the user is writing in.
  const writing = card.details.open && (document.activeElement === card.input || !!card.input.value.trim());
  if (card.details.open !== open && !writing) card.details.open = open;
  if (card.signature === signature) return;
  card.signature = signature;
  card.root.className = `card${item.status === "done" ? " done" : ""}${waiting ? " waiting" : ""}`;

  const meta = [id, item.type, item.assignee ? `@${item.assignee}` : "unassigned"];
  if (item.status === "done") meta.push("✓ done");
  else if (item.response !== null) meta.push("answered");
  if (item.comments.length) meta.push(`${item.comments.length} comment${item.comments.length > 1 ? "s" : ""}`);
  card.summary.replaceChildren(
    el("span", { className: "title", textContent: item.title }),
    el("span", { className: "meta" }, meta.join(" · "), blocked ? el("span", { className: "blocked", textContent: " · blocked" }) : null),
  );

  const info = [];
  if (item.detail) info.push(el("p", { className: "pre", textContent: item.detail }));
  const relation = (label, ids) => {
    if (ids.length) info.push(el("div", { className: "relations" }, el("strong", { textContent: label }), ...related(ids)));
  };
  relation("Parent", item.parent ? [item.parent] : []);
  relation("Children", children);
  relation("Depends on", item.depends_on);
  for (const note of item.comments) {
    info.push(el("p", { className: "pre", textContent: `${note.actor}: ${note.text}` }));
  }
  if (item.response !== null) info.push(el("p", { className: "pre answer", textContent: `Response: ${item.response}` }));
  if (item.resolution !== null) info.push(el("p", { className: "pre answer", textContent: `Resolution: ${item.resolution}` }));
  card.info.replaceChildren(...info);

  const button = (label, onclick, primary) => el("button", { type: "button", textContent: label, onclick, className: primary ? "primary" : "", disabled: !!card.busy });
  const draft = () => card.input.value;
  const withDraft = (action) => () => {
    if (draft().trim()) act(card, { action, id, text: draft() }, true);
    else card.input.focus();
  };

  const done = item.status === "done";
  card.options.replaceChildren(...(done || archived ? [] : choices(item).map(([label, value]) => {
    const b = button(label, () => act(card, { action: "respond", id, text: value }, false));
    b.setAttribute("aria-pressed", String(item.response === value));
    return b;
  })));
  card.input.hidden = archived;
  const kept = done && draft().trim();
  card.notice.hidden = !kept;
  card.notice.textContent = kept ? "This item was completed. Your unsent text is kept; you can post it as a comment." : "";
  const actions = [];
  if (!archived) {
    if (!done) {
      const respond = button("Respond", withDraft("respond"), !!draft().trim());
      respond.classList.add("respond");
      actions.push(respond);
    }
    actions.push(button("Comment", withDraft("comment")));
    if (done) actions.push(button("Reopen", () => act(card, { action: "reopen", id }, false)));
    else {
      const complete = button("Complete", () => act(card, { action: "done", id, text: draft().trim() ? draft() : item.response }, true));
      complete.classList.add("complete");
      actions.push(complete);
    }
  }
  card.actions.replaceChildren(...actions);
}

// Make `parent` contain exactly `nodes`, moving as little as possible.
function reconcile(parent, nodes) {
  const wanted = new Set(nodes);
  for (const child of [...parent.children]) if (!wanted.has(child)) child.remove();
  nodes.forEach((node, index) => {
    if (parent.children[index] !== node) parent.insertBefore(node, parent.children[index] || null);
  });
}

const headings = new Map();
function heading(text) {
  if (!headings.has(text)) headings.set(text, el("h2", { textContent: text }));
  return headings.get(text);
}

function setOptions(select, values, all) {
  const current = select.value;
  const wanted = ["", ...values];
  if (current && !values.includes(current)) wanted.push(current);
  if (JSON.stringify([...select.options].map((o) => o.value)) === JSON.stringify(wanted)) return;
  select.replaceChildren(...wanted.map((v) => new Option(v || all, v)));
  select.value = current;
}

function renderItems(list) {
  const items = Object.values(list.items)
    .filter((i) => i.status !== "removed")
    .sort((a, b) => Number(a.id.slice(a.id.lastIndexOf("-") + 1)) - Number(b.id.slice(b.id.lastIndexOf("-") + 1)));
  const types = [...new Set(items.map((i) => i.type))].sort();
  setOptions($("type"), types, "All types");
  setOptions($("assignee"), [...new Set(items.map((i) => i.assignee).filter(Boolean))].sort(), "Everyone");
  const known = ["item", "question", "task", "followup", "decision", "approval", "concern", "idea", "assumption"];
  $("types").replaceChildren(...[...new Set([...known, ...types])].map((t) => el("option", { value: t })));

  const done = items.filter((i) => i.status === "done").length;
  const waiting = list.archived ? 0 : items.filter(needsUser).length;
  const progress = el("progress", { max: items.length || 1, value: done });
  progress.setAttribute("aria-label", "Resolved items");
  $("summary").replaceChildren(
    `${done}/${items.length} resolved · ${waiting} waiting for you${list.archived ? " · archived (read-only)" : ""}`,
    progress,
  );

  const hashed = location.hash.slice(1);
  const visible = items.filter((i) =>
    (!$("type").value || i.type === $("type").value) &&
    (!$("assignee").value || i.assignee === $("assignee").value) &&
    ($("resolved").checked || i.status === "open" || i.id === hashed ||
      // keep a card that holds unsent text
      !!cards.get(i.id)?.input.value.trim()));

  const nodes = [];
  const place = (item, depth) => {
    if (!cards.has(item.id)) cards.set(item.id, createCard(item.id));
    const card = cards.get(item.id);
    updateCard(card, item, list.archived);
    card.root.style.marginLeft = `${Math.min(depth, 5) * 16}px`;
    nodes.push(card.root);
  };

  if ($("tree").checked) {
    const shown = new Set(visible.map((i) => i.id));
    const seen = new Set();
    const walk = (item, depth) => {
      if (seen.has(item.id)) return;
      seen.add(item.id);
      place(item, depth);
      for (const child of visible.filter((c) => c.parent === item.id)) walk(child, depth + 1);
    };
    for (const item of visible.filter((i) => !shown.has(i.parent))) walk(item, 0);
  } else {
    visible.filter(needsUser).forEach((i) => held.add(i.id));
    const first = list.archived ? [] : visible.filter((i) => i.status === "open" && held.has(i.id));
    if (first.length) {
      nodes.push(heading("Waiting for you"));
      first.forEach((i) => place(i, 0));
    }
    for (const type of types) {
      const group = visible.filter((i) => i.type === type && !first.includes(i));
      if (!group.length) continue;
      nodes.push(heading(type));
      group.forEach((i) => place(i, 0));
    }
  }
  if (!nodes.length) {
    const why = !items.length ? "No items yet." : done === items.length ? "Everything is resolved. Tick “Show resolved” to review." : "No items match these filters.";
    nodes.push(el("p", { className: "empty", textContent: why }));
  }
  reconcile($("content"), nodes);
}

function renderOverview() {
  const rows = Object.entries(state.lists)
    .sort(([, a], [, b]) => a.archived - b.archived || a.title.localeCompare(b.title))
    .map(([p, list]) => {
      const items = Object.values(list.items).filter((i) => i.status !== "removed");
      const done = items.filter((i) => i.status === "done").length;
      const waiting = list.archived ? 0 : items.filter(needsUser).length;
      return el("a", { className: "listing", href: `/${encodeURIComponent(p)}` },
        el("span", { className: "title", textContent: list.title }),
        el("span", { className: "meta", textContent: `${p} · ${done}/${items.length} resolved · ${waiting} waiting for you${list.archived ? " · archived" : ""}` }));
    });
  if (!rows.length) rows.push(el("p", { className: "empty", textContent: "No checklists in this workspace yet. Create one with: check init \"Title\"" }));
  $("content").replaceChildren(...rows);
}

function describe(event) {
  const data = event.data;
  const value = data.comment ?? data.response ?? data.resolution ?? data.title ?? data.assignee ?? data.type ?? data.parent ?? data.depends_on?.join(", ") ?? "";
  const time = new Date(event.at).toLocaleString();
  return `#${event.seq} ${time} · ${event.actor} · ${event.action}${event.id ? ` · ${event.id}` : ""}${value ? `\n${value}` : ""}`;
}

function renderHistory() {
  if (!$("log").open) return;
  const events = state.history.filter((e) => e.prefix === prefix).slice(-200).reverse();
  $("events").replaceChildren(...events.map((e) => el("li", { textContent: describe(e) })));
}

function render() {
  const list = Object.hasOwn(state.lists, prefix) ? state.lists[prefix] : null;
  const title = prefix ? (list ? list.title : "Unknown checklist") : "Checklists";
  $("title").textContent = title;
  document.title = prefix ? `${title} · Check` : "Check";
  $("tools").hidden = $("log").hidden = !list;
  if (!prefix) {
    $("summary").replaceChildren();
    renderOverview();
    return;
  }
  if (!list) {
    $("summary").replaceChildren();
    $("content").replaceChildren(el("p", { className: "empty" }, `There is no list “${prefix}” in this workspace. `, el("a", { href: "/", textContent: "See all lists" })));
    return;
  }
  $("adder").hidden = list.archived;

  // Keep the reader's place: remember where one element sits and restore it.
  const focused = document.activeElement;
  const selection = focused?.tagName === "TEXTAREA" ? [focused.selectionStart, focused.selectionEnd] : null;
  const anchor = focused?.closest?.(".card") || (window.scrollY > 0 ? [...document.querySelectorAll(".card")].find((c) => c.getBoundingClientRect().bottom > 0) : null);
  const top = anchor?.getBoundingClientRect().top;

  renderItems(list);
  renderHistory();

  if (focused && focused !== document.body && focused.isConnected && document.activeElement !== focused) {
    focused.focus({ preventScroll: true });
    if (selection) focused.setSelectionRange(...selection);
  }
  if (anchor?.isConnected) window.scrollBy(0, anchor.getBoundingClientRect().top - top);
}

async function refresh() {
  if (refreshing) {
    again = true;
    return;
  }
  refreshing = true;
  try {
    do {
      again = false;
      const response = await fetch("/api/state", { cache: "no-store", headers: etag ? { "If-None-Match": etag } : {} });
      if (response.status !== 304) {
        if (!response.ok) {
          const body = await response.json().catch(() => ({}));
          throw new Error(body.error || "Cannot read the workspace");
        }
        state = await response.json();
        if (workspace && state.workspace !== workspace) {
          location.reload();
          return;
        }
        workspace = state.workspace;
        etag = response.headers.get("etag");
        render();
        if (!refresh.jumped && location.hash) {
          document.getElementById(location.hash.slice(1))?.scrollIntoView();
        }
        refresh.jumped = true;
      }
      $("connection").textContent = "● Live";
      loadError = "";
    } while (again);
  } catch (error) {
    const offline = error instanceof TypeError;
    $("connection").textContent = offline ? "○ Disconnected — retrying" : "○ Error";
    loadError = offline ? "Cannot reach the Check server. Your unsent text is kept." : error.message;
    etag = null;
  } finally {
    refreshing = false;
    showError();
  }
}

for (const id of ["type", "assignee", "resolved", "tree"]) $(id).onchange = () => state && render();
$("log").ontoggle = () => state && renderHistory();
window.onhashchange = () => {
  const id = location.hash.slice(1);
  if (!state || !id) return;
  expanded.set(id, true);
  render();
  document.getElementById(id)?.scrollIntoView();
};
$("add").onsubmit = async (event) => {
  event.preventDefault();
  const form = event.target;
  const submit = form.querySelector("button");
  if (submit.disabled) return;
  submit.disabled = true;
  const data = new FormData(form);
  const { title, detail } = form.elements;
  const saved = await send({
    action: "add",
    prefix,
    title: data.get("title"),
    type: data.get("type"),
    assignee: data.get("assignee").trim() || null,
    detail: data.get("detail").trim() ? data.get("detail") : null,
  });
  if (saved) {
    // Keep anything typed while the request was on its way.
    if (title.value === data.get("title")) title.value = "";
    if (detail.value === data.get("detail").replace(/\r\n/g, "\n")) detail.value = "";
    title.focus();
  }
  submit.disabled = false;
};

refresh();
setInterval(refresh, 500);
