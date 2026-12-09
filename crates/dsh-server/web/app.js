// Веб-клиент DSH: один файл, без сборки. Токен — в localStorage, ходим только по /v1.
const TOKEN_KEY = "dsh.token";
const COLORS = { thinking: "#a855f7", running: "#3b82f6", editing: "#f59e0b", done: "#22c55e", idle: "#64748b" };
const LABEL = { thinking: "думает", running: "инструменты", editing: "правит", done: "готово", idle: "простой" };
const COLUMNS = [
  { id: "backlog", label: "Бэклог", color: "#94a3b8" },
  { id: "ready", label: "Нужно сделать", color: "#ec4899" },
  { id: "in-progress", label: "В работе", color: "#3b82f6" },
  { id: "in-review", label: "На ревью", color: "#06b6d4" },
  { id: "testing", label: "testing", color: "#f59e0b" },
  { id: "ready-to-merge", label: "Готово к слиянию", color: "#8b5cf6" },
  { id: "merged", label: "Влито", color: "#22c55e" },
  { id: "blocked", label: "Заблокировано", color: "#ef4444" },
];
const NEXT = { backlog: ["ready", "→ в очередь"], ready: ["in-progress", "взять"], "in-progress": ["in-review", "на ревью"], "in-review": ["testing", "на тесты"], testing: ["ready-to-merge", "к слиянию"], "ready-to-merge": ["merged", "влить"] };
const WIP = new Set(["in-progress", "in-review", "testing", "ready-to-merge"]);

const state = { screen: "live", boardId: null, boards: [], stream: null, overview: null };

const $ = (id) => document.getElementById(id);
const token = () => localStorage.getItem(TOKEN_KEY) || "";
const esc = (v) => String(v ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

function showToken(message) {
  $("token").style.display = "block";
  if (message) fail(message);
}
function fail(message) {
  const box = $("error");
  box.textContent = message || "";
  box.style.display = message ? "block" : "none";
}
function setLive(on, text) {
  $("liveDot").style.background = on ? "#22c55e" : "#ef4444";
  $("liveText").textContent = text;
}

async function api(path, options = {}) {
  const response = await fetch(path, {
    ...options,
    headers: {
      ...(token() ? { authorization: "Bearer " + token() } : {}),
      "content-type": "application/json",
      ...(options.headers || {}),
    },
  });
  if (response.status === 401) { localStorage.removeItem(TOKEN_KEY); showToken("Токен не принят."); throw new Error("401"); }
  if (!response.ok) {
    let detail = response.status + " " + response.statusText;
    try { const body = await response.json(); detail = body.detail || body.title || detail; } catch (_) {}
    throw new Error(detail);
  }
  return response.status === 204 ? null : response.json();
}

/* ── экран «Кто работает» ───────────────────────────────────────── */
function renderOverview(data) {
  state.overview = data;
  const c = data.counts || {};
  const tiles = [
    ["работают", c.working], ["думают", c.thinking], ["инструменты", c.running],
    ["правят", c.editing], ["завершили", c.done], ["простаивают", c.idle],
  ];
  const groups = (data.workspaces || []).filter((g) => (g.sessions || []).length || (g.boards || []).length);
  $("screen").innerHTML = `
    <div class="grid tiles" style="margin-bottom:12px">
      ${tiles.map(([label, value]) => `<div class="tile"><b>${value ?? 0}</b><span>${label}</span></div>`).join("")}
    </div>
    ${data.incidents_open ? `<div class="ws" style="margin-bottom:12px"><div class="ws-head"><b style="color:var(--bad)">Инцидентов: ${data.incidents_open}</b></div></div>` : ""}
    <div class="grid" style="grid-template-columns:repeat(auto-fill,minmax(320px,1fr))">
      ${groups.map((group) => `
        <section class="ws">
          <div class="ws-head"><b>${esc(group.name)}</b><span class="path">${esc(group.path || "")}</span>
            <span class="count">${(group.sessions || []).length} сесс.</span></div>
          <div class="sessions">
            ${(group.sessions || []).map((s) => {
              const st = s.activity || "idle";
              return `<span class="chip ${s.busy ? "busy" : ""}">
                <span class="dot" style="background:${COLORS[st]}"></span>
                ${esc(s.name || s.id)}${s.role ? `<span class="role">${esc(s.role)}</span>` : ""}
                <span class="muted" style="font-size:10px">${LABEL[st] || st}</span></span>`;
            }).join("") || '<span class="muted" style="font-size:12px">нет сессий</span>'}
          </div>
          ${(group.boards || []).length ? `<div class="boards">${group.boards.map((b) => `<span class="board-pill">${esc(b.name)} · в работе ${b.in_progress}</span>`).join("")}</div>` : ""}
        </section>`).join("")}
    </div>`;
}

async function loadOverview() {
  renderOverview(await api("/v1/overview"));
}

async function connectStream() {
  if (state.stream) { state.stream.abort(); state.stream = null; }
  if (!token()) { showToken(""); return; }
  const controller = new AbortController();
  state.stream = controller;
  try {
    const response = await fetch("/v1/overview/events", { headers: { authorization: "Bearer " + token() }, signal: controller.signal });
    if (response.status === 401) { showToken("Токен не принят."); return; }
    if (!response.ok || !response.body) throw new Error("HTTP " + response.status);
    setLive(true, "поток");
    const reader = response.body.getReader();
    const decoder = new TextDecoder();
    let buffer = "";
    while (true) {
      const { value, done } = await reader.read();
      if (done) break;
      buffer += decoder.decode(value, { stream: true });
      const frames = buffer.split("\n\n");
      buffer = frames.pop() || "";
      for (const frame of frames) {
        const line = frame.split("\n").find((l) => l.startsWith("data: "));
        if (!line) continue;
        try {
          const data = JSON.parse(line.slice(6));
          if (state.screen === "live") renderOverview(data);
          else state.overview = data;
        } catch (_) {}
      }
    }
    setLive(false, "поток закрыт");
  } catch (error) {
    if (controller.signal.aborted) return;
    setLive(false, "опрос");
    setInterval(() => { if (state.screen === "live") loadOverview().catch(() => {}); }, 3000);
  }
}

/* ── экран «Доска» ─────────────────────────────────────────────── */
async function loadBoards() {
  const data = await api("/v1/boards");
  state.boards = data.boards || [];
  if (!state.boards.length) {
    $("screen").innerHTML = `<div class="ws"><div class="ws-head"><b>Досок нет</b></div>
      <div class="sessions muted" style="font-size:12px">Доски создаются автоматически для проектов с .kanban/tasks,
      или через <code>POST /v1/boards</code>.</div></div>`;
    return;
  }
  if (!state.boardId || !state.boards.some((b) => b.id === state.boardId)) state.boardId = state.boards[0].id;
  renderBoardShell();
  await loadBoard();
}

function renderBoardShell() {
  $("screen").innerHTML = `
    <div class="row" style="margin-bottom:10px">
      <select id="boardSelect">${state.boards.map((b) => `<option value="${b.id}" ${b.id === state.boardId ? "selected" : ""}>${esc(b.name)}</option>`).join("")}</select>
      <button class="small" id="claim">Взять работу</button>
      <span class="muted" id="wipInfo" style="font-size:11px"></span>
    </div>
    <div class="columns" id="columns"></div>`;
  $("boardSelect").addEventListener("change", (event) => { state.boardId = event.target.value; loadBoard().catch((e) => fail(e.message)); });
  $("claim").addEventListener("click", claim);
}

async function loadBoard() {
  const data = await api("/v1/boards/" + state.boardId);
  const cards = data.cards || [];
  const busy = cards.filter((c) => WIP.has(c.column)).length;
  $("wipInfo").textContent = `WIP ${busy}/${data.board.wip_limit}`;
  $("columns").innerHTML = COLUMNS.map((column) => {
    const list = cards.filter((card) => card.column === column.id);
    return `<section class="col">
      <header><span class="dot" style="background:${column.color}"></span><span>${column.label}</span>
        <span style="margin-left:auto">${list.length}</span></header>
      <div class="cards">${list.map((card) => cardHtml(card, column.color)).join("") || '<span class="muted" style="font-size:11px">пусто</span>'}</div>
    </section>`;
  }).join("");
  document.querySelectorAll("[data-move]").forEach((b) => b.addEventListener("click", () => move(b.dataset.card, b.dataset.to)));
  document.querySelectorAll("[data-accept]").forEach((b) => b.addEventListener("click", () => accept(b.dataset.card, Number(b.dataset.accept))));
  document.querySelectorAll("[data-nack]").forEach((b) => b.addEventListener("click", () => nack(b.dataset.nack)));
}

function cardHtml(card, color) {
  const done = (card.acceptance || []).filter((a) => a.done).length;
  const total = (card.acceptance || []).length;
  const next = NEXT[card.column];
  const actions = [];
  if (next) actions.push(`<button class="small" data-card="${card.id}" data-move="${card.id}" data-to="${next[0]}">${next[1]}</button>`);
  if (WIP.has(card.column)) actions.push(`<button class="small" data-nack="${card.id}">NACK</button>`);
  if (card.column === "blocked") actions.push(`<button class="small" data-card="${card.id}" data-move="${card.id}" data-to="backlog">в бэклог</button>`);
  (card.acceptance || []).forEach((item, index) => {
    if (!item.done) actions.push(`<button class="small" data-accept="${index}" data-card="${card.id}">✓ ${esc(String(item.text).slice(0, 32))}</button>`);
  });
  return `<article class="card" style="border-left-color:${color}">
    <div class="meta">${card.external_id ? `<span>#${esc(card.external_id)}</span>` : ""}
      <span class="pill">${esc(card.column)}</span>
      ${card.role ? `<span class="pill line">${esc(card.role)}</span>` : ""}
      ${card.tokens ? `<span>${humanTokens(card.tokens)}</span>` : ""}
      <span style="margin-left:auto">v${card.version}</span></div>
    <div class="title">${esc(card.title)}</div>
    ${card.branch ? `<div class="meta">${esc(card.branch)}</div>` : ""}
    ${card.blocked_reason ? `<div class="meta" style="color:#f97316">${esc(card.blocked_reason)}</div>` : ""}
    ${total ? `<div class="bar" title="${done}/${total}"><i style="width:${(done / total) * 100}%"></i></div>` : ""}
    <div class="actions">${actions.join("")}</div>
  </article>`;
}

function humanTokens(value) {
  const n = Number(value) || 0;
  if (n >= 1e9) return (n / 1e9).toFixed(1).replace(".", ",") + "G";
  if (n >= 1e6) return (n / 1e6).toFixed(1).replace(".", ",") + "M";
  if (n >= 1e3) return Math.round(n / 1e3) + "k";
  return String(n);
}

async function move(cardId, to) {
  try { fail(""); await api(`/v1/cards/${cardId}/move`, { method: "POST", body: JSON.stringify({ to, actor: "web" }) }); await loadBoard(); }
  catch (error) { fail(error.message); }
}
async function accept(cardId, position) {
  try { fail(""); await api(`/v1/cards/${cardId}/acceptance/${position}/complete`, { method: "POST" }); await loadBoard(); }
  catch (error) { fail(error.message); }
}
async function nack(cardId) {
  const reason = prompt("Причина возврата:") || "нужны правки";
  try { fail(""); await api(`/v1/cards/${cardId}/nack`, { method: "POST", body: JSON.stringify({ reason, actor: "web" }) }); await loadBoard(); }
  catch (error) { fail(error.message); }
}
async function claim() {
  try {
    fail("");
    const result = await api(`/v1/boards/${state.boardId}/claim`, { method: "POST", body: JSON.stringify({ role: "worker", owner: "web" }) });
    if (!result || !result.card) fail("Свободной работы нет или WIP-лимит исчерпан");
    await loadBoard();
  } catch (error) { fail(error.message); }
}

/* ── экран «Сессии» ────────────────────────────────────────────── */
async function loadSessions() {
  const data = await api("/v1/sessions");
  const list = data.sessions || [];
  $("screen").innerHTML = `<section class="ws">
    <div class="ws-head"><b>Сессии</b><span class="count">${list.length}</span></div>
    <div class="sessions">${list.map((s) => {
      const st = s.activity || "idle";
      return `<span class="chip ${s.lifecycle === "working" ? "busy" : ""}">
        <span class="dot" style="background:${COLORS[st]}"></span>${esc(s.id)}
        ${s.role ? `<span class="role">${esc(s.role)}</span>` : ""}
        <span class="muted" style="font-size:10px">${LABEL[st] || st}</span></span>`;
    }).join("") || '<span class="muted" style="font-size:12px">сессий нет</span>'}</div></section>`;
}

/* ── маршрутизация ─────────────────────────────────────────────── */
function route() {
  const name = (location.hash || "#live").slice(1);
  state.screen = ["live", "board", "sessions"].includes(name) ? name : "live";
  document.querySelectorAll("nav a.tab").forEach((tab) => tab.classList.toggle("active", tab.dataset.screen === state.screen));
  fail("");
  const run = { live: loadOverview, board: loadBoards, sessions: loadSessions }[state.screen];
  run().catch((error) => fail(error.message));
}

$("tokenSave").addEventListener("click", () => {
  const value = $("tokenInput").value.trim();
  if (!value) return;
  localStorage.setItem(TOKEN_KEY, value);
  $("token").style.display = "none";
  fail("");
  connectStream();
  route();
});
$("refresh").addEventListener("click", () => route());
window.addEventListener("hashchange", route);
if (!token()) showToken(""); else { connectStream(); route(); }
