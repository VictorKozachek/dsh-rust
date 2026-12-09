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

const state = { screen: "live", boardId: null, boards: [], stream: null, overview: null, teamId: null };
// Таблица экранов: заполняется после объявления функций (см. конец файла), чтобы не ловить TDZ.
const SCREENS = {};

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
  const raw = (location.hash || "#live").slice(1);
  const [name, arg] = raw.split("/");
  if (name === "chat" && arg) { state.chatSession = decodeURIComponent(arg); }
  state.screen = ["live", "board", "sessions", "team", "tree", "chat"].includes(name) ? name : "live";
  document.querySelectorAll("nav a.tab").forEach((tab) => tab.classList.toggle("active", tab.dataset.screen === state.screen));
  fail("");
  const run = state.screen === "chat"
    ? () => loadChat(state.chatSession)
    : (SCREENS[state.screen] || loadOverview);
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

/* ── экран «Команда» ───────────────────────────────────────────── */
async function loadTeams() {
  const data = await api("/v1/teams");
  const teams = data.teams || [];
  if (!teams.length) {
    $("screen").innerHTML = `<section class="ws"><div class="ws-head"><b>Команд нет</b></div>
      <div class="sessions muted" style="font-size:12px">Создай команду: <code>POST /v1/teams {workspace_id, name}</code>.</div></section>`;
    return;
  }
  if (!state.teamId || !teams.some((t) => t.id === state.teamId)) state.teamId = teams[0].id;
  await renderTeam(teams);
}

async function renderTeam(teams) {
  const team = teams.find((t) => t.id === state.teamId) || teams[0];
  const [status, periods, meetings, cards] = await Promise.all([
    api(`/v1/teams/${team.id}/status`),
    api(`/v1/teams/${team.id}/periods`),
    api(`/v1/teams/${team.id}/meetings?open_only=false`),
    api(`/v1/boards/${team.board_id}/cards`),
  ]);
  const columns = status.columns || {};
  const requests = status.requests || [];
  const boardCards = cards.cards || [];
  const backlog = boardCards.filter((c) => c.column === "backlog");
  const activePeriod = (periods.periods || []).find((p) => p.state !== "closed");

  $("screen").innerHTML = `
    <div class="row" style="margin-bottom:12px">
      <select id="teamSelect">${teams.map((t) => `<option value="${t.id}" ${t.id === team.id ? "selected" : ""}>${esc(t.name)}</option>`).join("")}</select>
      <button class="small" id="reportBtn">Отчёт</button>
      <button class="small" id="reportUpBtn">Отчёт наверх</button>
      <button class="small" id="periodBtn">Новый период</button>
      <button class="small" id="meetingBtn">Открыть встречу</button>
    </div>
    <div class="grid tiles" style="margin-bottom:12px">
      ${Object.entries(columns).filter(([, v]) => v).map(([k, v]) => `<div class="tile"><b>${v}</b><span>${esc(k)}</span></div>`).join("") || '<div class="tile"><b>0</b><span>карточек</span></div>'}
    </div>

    <section class="ws" style="margin-bottom:12px">
      <div class="ws-head"><b>Заявки</b><span class="count">${requests.length} открытых</span></div>
      <div class="sessions" style="flex-direction:column;align-items:stretch">
        ${requests.map((r) => `<div class="card">
          <div class="meta"><span class="pill line">${esc(r.from)}</span><span>${esc(r.status)}</span></div>
          <div class="title">${esc(r.title)}</div>
          ${r.body ? `<div class="meta">${esc(String(r.body).slice(0, 160))}</div>` : ""}
          <div class="actions">
            <button class="small" data-accept-request="${r.id}">принять</button>
            <button class="small" data-clarify-request="${r.id}">уточнить</button>
            <button class="small" data-reject-request="${r.id}">отклонить</button>
          </div></div>`).join("") || '<span class="muted" style="font-size:12px">нет открытых заявок</span>'}
      </div>
    </section>

    <section class="ws" style="margin-bottom:12px">
      <div class="ws-head"><b>Период</b><span class="count">${activePeriod ? esc(activePeriod.name) : "не открыт"}</span></div>
      <div class="sessions" style="flex-direction:column;align-items:stretch">
        ${activePeriod ? `<div class="meta">карточек в плане: ${(activePeriod.cards || []).length}
          <button class="small" id="closePeriodBtn" data-period="${activePeriod.id}">закрыть период</button></div>` : ""}
        ${backlog.length ? `<div style="margin-top:6px"><div class="meta">отобрать из бэклога:</div>
          ${backlog.map((c) => `<label class="meta" style="display:flex;gap:6px;align-items:center;margin-top:4px">
            <input type="checkbox" data-plan-card="${c.id}"> ${esc(c.title)}</label>`).join("")}
          <button class="small primary" id="planBtn" style="margin-top:6px">Запланировать выбранные</button></div>` : '<div class="meta">бэклог пуст</div>'}
      </div>
    </section>

    <section class="ws">
      <div class="ws-head"><b>Встречи</b><span class="count">${(meetings.meetings || []).length}</span></div>
      <div class="sessions" style="flex-direction:column;align-items:stretch">
        ${(meetings.meetings || []).map((m) => `<div class="card">
          <div class="meta"><span class="pill line">${esc(m.kind)}</span><span>${m.open ? "идёт" : "закрыта"}</span></div>
          <div class="title">${esc((m.agenda || []).join(" · ") || "без повестки")}</div>
          ${m.decisions && m.decisions.length ? `<div class="meta">решений: ${m.decisions.length}</div>` : ""}
          ${m.open ? `<div class="actions"><button class="small" data-close-meeting="${m.id}">закрыть с решением</button></div>` : ""}
        </div>`).join("") || '<span class="muted" style="font-size:12px">встреч нет</span>'}
      </div>
    </section>`;

  $("teamSelect").addEventListener("change", (e) => { state.teamId = e.target.value; loadTeams().catch((err) => fail(err.message)); });
  $("reportBtn").addEventListener("click", () => report(team.id));
  $("reportUpBtn").addEventListener("click", () => reportUp(team.id));
  $("periodBtn").addEventListener("click", () => newPeriod(team.id));
  $("meetingBtn").addEventListener("click", () => openMeeting(team.id));
  document.querySelectorAll("[data-accept-request]").forEach((b) => b.addEventListener("click", () => decideRequest(team.id, b.dataset.acceptRequest, "accept")));
  document.querySelectorAll("[data-clarify-request]").forEach((b) => b.addEventListener("click", () => decideRequest(team.id, b.dataset.clarifyRequest, "clarify")));
  document.querySelectorAll("[data-reject-request]").forEach((b) => b.addEventListener("click", () => decideRequest(team.id, b.dataset.rejectRequest, "reject")));
  const planBtn = $("planBtn");
  if (planBtn) planBtn.addEventListener("click", () => planPeriod(activePeriod));
  const closePeriodBtn = $("closePeriodBtn");
  if (closePeriodBtn) closePeriodBtn.addEventListener("click", () => closePeriod(closePeriodBtn.dataset.period));
  document.querySelectorAll("[data-close-meeting]").forEach((b) => b.addEventListener("click", () => closeMeeting(b.dataset.closeMeeting)));
}

async function decideRequest(teamId, requestId, action) {
  const payload = { action };
  if (action === "accept") { payload.acceptance = ["сделано и проверено"]; payload.role = "worker"; }
  else payload.reason = prompt(action === "reject" ? "Причина отказа:" : "Что уточнить?") || "нужно уточнение";
  try { fail(""); await api(`/v1/teams/${teamId}/requests/${requestId}/decide`, { method: "POST", body: JSON.stringify(payload) }); await loadTeams(); }
  catch (error) { fail(error.message); }
}

async function newPeriod(teamId) {
  const name = prompt("Название периода:", "спринт");
  if (!name) return;
  try { fail(""); await api(`/v1/teams/${teamId}/periods`, { method: "POST", body: JSON.stringify({ name, days: 14 }) }); await loadTeams(); }
  catch (error) { fail(error.message); }
}

async function planPeriod(period) {
  if (!period) return;
  const cards = Array.from(document.querySelectorAll("[data-plan-card]:checked")).map((el) => el.dataset.planCard);
  if (!cards.length) { fail("Выбери карточки из бэклога"); return; }
  try { fail(""); await api(`/v1/periods/${period.id}/plan`, { method: "POST", body: JSON.stringify({ cards }) }); await loadTeams(); }
  catch (error) { fail(error.message); }
}

async function closePeriod(periodId) {
  try { fail(""); const report = await api(`/v1/periods/${periodId}/close`, { method: "POST" }); fail(`Период закрыт: план ${report.planned}, влито ${report.done}, перенос ${report.carry_over}`); await loadTeams(); }
  catch (error) { fail(error.message); }
}

async function openMeeting(teamId) {
  const agenda = prompt("Повестка (через запятую):", "блокеры, прогресс");
  try { fail(""); await api(`/v1/teams/${teamId}/meetings`, { method: "POST", body: JSON.stringify({ kind: "daily", agenda: (agenda || "").split(",").map((s) => s.trim()).filter(Boolean) }) }); await loadTeams(); }
  catch (error) { fail(error.message); }
}

async function closeMeeting(meetingId) {
  const text = prompt("Решение встречи:");
  if (!text) return;
  try { fail(""); await api(`/v1/meetings/${meetingId}/close`, { method: "POST", body: JSON.stringify({ decisions: [{ kind: "decision", text }], minutes: "" }) }); await loadTeams(); }
  catch (error) { fail(error.message); }
}

async function report(teamId) {
  try { fail(""); const data = await api(`/v1/teams/${teamId}/report`, { method: "POST" }); fail(data.summary); }
  catch (error) { fail(error.message); }
}

async function reportUp(teamId) {
  try {
    fail("");
    const data = await api(`/v1/teams/${teamId}/report/up`, { method: "POST" });
    fail(data.delivered ? `Отчёт доставлен: ${data.to_session}` : `Не доставлен: ${data.reason}`);
  } catch (error) { fail(error.message); }
}

Object.assign(SCREENS, { live: loadOverview, board: loadBoards, sessions: loadSessions, team: loadTeams });

if (!token()) showToken(""); else { connectStream(); route(); }

/* ── экран «Дерево» ────────────────────────────────────────────── */
async function loadTree() {
  const [overview, workspaces] = await Promise.all([api("/v1/overview"), api("/v1/workspaces")]);
  const list = workspaces.workspaces || [];
  const sessionsByWs = {};
  for (const group of overview.workspaces || []) sessionsByWs[group.id] = group;
  const byParent = {};
  for (const ws of list) {
    const key = ws.parent_id || "root";
    (byParent[key] = byParent[key] || []).push(ws);
  }
  const renderNode = (ws, depth) => {
    const group = sessionsByWs[ws.id] || { sessions: [], boards: [] };
    const pad = 12 + depth * 18;
    const sessions = (group.sessions || []).map((s) => {
      const st = s.activity || "idle";
      return `<a class="chip ${s.busy ? "busy" : ""}" href="#chat/${encodeURIComponent(s.id)}" style="text-decoration:none;color:inherit">
        <span class="dot" style="background:${COLORS[st]}"></span>${esc(s.name || s.id)}
        ${s.role ? `<span class="role">${esc(s.role)}</span>` : ""}</a>`;
    }).join("") || '<span class="muted" style="font-size:11px">нет сессий</span>';
    const boards = (group.boards || []).map((b) => `<span class="board-pill">${esc(b.name)} · ${b.in_progress}</span>`).join("");
    const children = (byParent[ws.id] || []).map((child) => renderNode(child, depth + 1)).join("");
    return `<div class="ws" style="margin-left:${pad}px;margin-bottom:8px">
      <div class="ws-head"><b>${esc(ws.name)}</b><span class="path">${esc(ws.path)}</span>
        <span class="count">${(group.sessions || []).length} сесс.</span></div>
      <div class="sessions">${sessions}</div>
      ${boards ? `<div class="boards">${boards}</div>` : ""}
    </div>${children}`;
  };
  const roots = (byParent.root || []).map((ws) => renderNode(ws, 0)).join("");
  $("screen").innerHTML = roots || '<div class="ws"><div class="ws-head"><b>Воркспейсов нет</b></div></div>';
}

/* ── экран «Чат» ───────────────────────────────────────────────── */
let chatTimer = null;

function messageText(message) {
  const parts = message.content || [];
  const text = parts.filter((p) => p.type === "text" && p.text).map((p) => p.text).join("\n");
  const tools = parts.filter((p) => p.type === "tool_call").map((p) => p.name);
  const results = parts.filter((p) => p.type === "tool_result").length;
  return { text, tools, results };
}

async function loadChat(sessionId) {
  const [messages, sessions] = await Promise.all([
    api(`/v1/sessions/${encodeURIComponent(sessionId)}/messages`),
    api("/v1/sessions"),
  ]);
  const info = (sessions.sessions || []).find((s) => s.id === sessionId);
  state.chatSession = sessionId;
  const items = messages.messages || [];
  $("screen").innerHTML = `
    <div class="ws" style="margin-bottom:10px">
      <div class="ws-head"><b>${esc(sessionId)}</b>
        <span class="path">${info ? esc(info.model || "") : ""}</span>
        <span class="count">${info ? esc(info.activity || "idle") : "—"}</span></div>
      <div class="sessions" style="font-size:12px">
        ${info && info.role ? `<span class="pill line">${esc(info.role)}</span>` : ""}
        <a href="#tree" style="font-size:11px">← дерево</a>
      </div>
    </div>
    <div id="messages" style="display:flex;flex-direction:column;gap:8px;margin-bottom:80px">
      ${items.map((m) => {
        const { text, tools, results } = messageText(m);
        const role = m.role || "?";
        const mine = role === "user";
        return `<div class="card" style="${mine ? "margin-left:auto;max-width:80%;border-left-color:var(--accent)" : "margin-right:auto;max-width:80%;"}">
          <div class="meta"><span class="pill line">${esc(role)}</span>
            ${tools.length ? `<span>инструменты: ${esc(tools.join(", "))}</span>` : ""}
            ${results ? `<span>результатов: ${results}</span>` : ""}</div>
          ${text ? `<div class="title" style="white-space:pre-wrap;font-weight:400">${esc(text)}</div>` : ""}
        </div>`;
      }).join("") || '<div class="muted" style="font-size:12px">сообщений пока нет</div>'}
    </div>
    <form id="composer" class="row" style="position:fixed;left:0;right:0;bottom:0;padding:10px 14px;background:var(--bg);border-top:1px solid var(--line)">
      <input id="composerInput" placeholder="сообщение сессии…" style="flex:1;min-width:0" autocomplete="off">
      <button class="primary" type="submit">Отправить</button>
    </form>`;
  const box = $("messages");
  box.scrollTop = box.scrollHeight;
  $("composer").addEventListener("submit", async (event) => {
    event.preventDefault();
    const input = $("composerInput");
    const content = input.value.trim();
    if (!content) return;
    input.value = "";
    try {
      await api(`/v1/sessions/${encodeURIComponent(sessionId)}/messages`, { method: "POST", body: JSON.stringify({ content }) });
      await loadChat(sessionId);
    } catch (error) { fail(error.message); }
  });
  if (chatTimer) clearInterval(chatTimer);
  chatTimer = setInterval(() => {
    if (state.screen !== "chat") { clearInterval(chatTimer); chatTimer = null; return; }
    loadChat(sessionId).catch(() => {});
  }, 2000);
}

Object.assign(SCREENS, { tree: loadTree, chat: () => loadChat(state.chatSession) });
