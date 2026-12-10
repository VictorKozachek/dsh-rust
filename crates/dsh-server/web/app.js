// Веб-клиент DSH: слева проекты, в центре чат/сводка, справа панель (доска, сессии, команда).
// Один файл, без сборки. Токен — в localStorage, только в заголовке Authorization.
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

const state = {
  projectId: null,
  sessionId: null,
  tab: "board",
  projects: [],
  sessionsByProject: {},
  teams: [],
  boards: [],
  stream: null,
  chatTimer: null,
};

const $ = (id) => document.getElementById(id);
const token = () => localStorage.getItem(TOKEN_KEY) || "";
const esc = (v) => String(v ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
const humanTokens = (n) => {
  n = Number(n) || 0;
  if (n >= 1e9) return (n / 1e9).toFixed(1).replace(".", ",") + "G";
  if (n >= 1e6) return (n / 1e6).toFixed(1).replace(".", ",") + "M";
  if (n >= 1e3) return Math.round(n / 1e3) + "k";
  return String(n);
};

function fail(message) {
  const box = $("error");
  box.textContent = message || "";
  box.style.display = message ? "block" : "none";
}
function showToken(message) {
  $("token").style.display = "block";
  if (message) fail(message);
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
  if (response.status === 401) {
    localStorage.removeItem(TOKEN_KEY);
    showToken("Токен не принят: bin/dsh-board.sh token");
    throw new Error("401");
  }
  if (!response.ok) {
    let detail = response.status + " " + response.statusText;
    try { const body = await response.json(); detail = body.detail || body.title || detail; } catch (_) {}
    throw new Error(detail);
  }
  return response.status === 204 ? null : response.json();
}

/* ── данные ────────────────────────────────────────────────────── */
async function loadAll() {
  const [overview, workspaces, teams, boards] = await Promise.all([
    api("/v1/overview"),
    api("/v1/workspaces"),
    api("/v1/teams"),
    api("/v1/boards"),
  ]);
  state.overview = overview;
  state.projects = workspaces.workspaces || [];
  state.teams = teams.teams || [];
  state.boards = boards.boards || [];
  state.sessionsByProject = {};
  for (const group of overview.workspaces || []) {
    state.sessionsByProject[group.id] = group.sessions || [];
  }
  if (!state.projectId) {
    const first = state.projects.find((p) => (state.sessionsByProject[p.id] || []).length || boardOf(p.id));
    state.projectId = first ? first.id : (state.projects[0] || {}).id || null;
  }
  render();
}

const boardOf = (projectId) => state.boards.find((b) => b.workspace_id === projectId);
const teamsOf = (projectId) => state.teams.filter((t) => t.workspace_id === projectId);
const projectOf = (id) => state.projects.find((p) => p.id === id);
const sessionsOf = (id) => state.sessionsByProject[id] || [];

/* ── левая колонка: проекты ────────────────────────────────────── */
function renderSidebar() {
  const roots = state.projects.filter((p) => !p.parent_id);
  const childrenOf = (id) => state.projects.filter((p) => p.parent_id === id);
  const node = (project, depth) => {
    const sessions = sessionsOf(project.id);
    const active = project.id === state.projectId;
    const children = childrenOf(project.id);
    return `<div class="node" style="padding-left:${8 + depth * 12}px">
      <a href="#" class="nodeRow ${active ? "active" : ""}" data-project="${project.id}">
        <span class="nodeName">${esc(project.name)}</span>
        <span class="nodeCount">${sessions.length}</span>
      </a>
      ${sessions.map((s) => {
        const st = s.activity || "idle";
        return `<a href="#" class="sessRow ${s.id === state.sessionId ? "active" : ""}" data-session="${esc(s.id)}">
          <span class="dot" style="background:${COLORS[st]}"></span>
          <span class="sessName">${esc(s.name || s.id)}</span>
          <span class="sessRole">${esc(s.role || "")}</span>
        </a>`;
      }).join("")}
      ${children.map((child) => node(child, depth + 1)).join("")}
    </div>`;
  };
  $("sidebar").innerHTML = `<div class="railTitle">Проекты</div>${roots.map((p) => node(p, 0)).join("")}`;
}

/* ── центр: чат или сводка проекта ─────────────────────────────── */
async function renderCenter() {
  const center = $("center");
  if (state.sessionId) {
    await renderChat(center);
    return;
  }
  if (state.chatTimer) { clearInterval(state.chatTimer); state.chatTimer = null; }
  const project = projectOf(state.projectId);
  if (!project) { center.innerHTML = '<div class="empty">Выбери проект слева</div>'; return; }
  const sessions = sessionsOf(project.id);
  const counts = {};
  for (const s of sessions) counts[s.activity || "idle"] = (counts[s.activity || "idle"] || 0) + 1;
  const board = boardOf(project.id);
  center.innerHTML = `
    <div class="centerHead"><b>${esc(project.name)}</b><span class="muted path">${esc(project.path)}</span></div>
    <div class="grid tiles" style="margin-bottom:12px">
      <div class="tile"><b>${sessions.length}</b><span>сессий</span></div>
      <div class="tile"><b>${counts.thinking || 0}</b><span>думают</span></div>
      <div class="tile"><b>${counts.running || 0}</b><span>инструменты</span></div>
      <div class="tile"><b>${counts.editing || 0}</b><span>правят</span></div>
      <div class="tile"><b>${board ? board.wip_limit : "–"}</b><span>WIP доски</span></div>
    </div>
    <div class="ws">
      <div class="ws-head"><b>Сессии проекта</b><span class="count">${sessions.length}</span></div>
      <div class="sessions">${sessions.map((s) => {
        const st = s.activity || "idle";
        return `<a class="chip ${s.busy ? "busy" : ""}" href="#" data-session="${esc(s.id)}">
          <span class="dot" style="background:${COLORS[st]}"></span>${esc(s.name || s.id)}
          ${s.role ? `<span class="role">${esc(s.role)}</span>` : ""}
          <span class="muted" style="font-size:10px">${LABEL[st] || st}</span></a>`;
      }).join("") || '<span class="muted" style="font-size:12px">сессий нет</span>'}</div>
    </div>`;
}

/* ── чат ───────────────────────────────────────────────────────── */
function messageText(message) {
  const parts = message.content || [];
  const text = parts.filter((p) => p.type === "text" && p.text).map((p) => p.text).join("\n");
  const tools = parts.filter((p) => p.type === "tool_call").map((p) => p.name);
  const results = parts.filter((p) => p.type === "tool_result").length;
  return { text, tools, results };
}

async function renderChat(center) {
  const sessionId = state.sessionId;
  const [messages, sessions] = await Promise.all([
    api(`/v1/sessions/${encodeURIComponent(sessionId)}/messages`),
    api("/v1/sessions"),
  ]);
  const info = (sessions.sessions || []).find((s) => s.id === sessionId);
  const items = messages.messages || [];
  center.innerHTML = `
    <div class="centerHead"><b>${esc(sessionId)}</b>
      <span class="muted">${info ? esc(info.activity || "idle") : ""}</span>
      ${info && info.role ? `<span class="pill line">${esc(info.role)}</span>` : ""}
      <span class="spacer"></span><button class="small ghost" id="closeChat">закрыть</button></div>
    <div class="chat" id="messages">
      ${items.map((m) => {
        const { text, tools, results } = messageText(m);
        const mine = (m.role || "") === "user";
        return `<div class="msg ${mine ? "mine" : ""}">
          <div class="meta"><span class="pill line">${esc(m.role || "?")}</span>
            ${tools.length ? `<span>инструменты: ${esc(tools.join(", "))}</span>` : ""}
            ${results ? `<span>результатов: ${results}</span>` : ""}</div>
          ${text ? `<div class="text">${esc(text)}</div>` : ""}
        </div>`;
      }).join("") || '<div class="muted" style="font-size:12px">сообщений пока нет</div>'}
    </div>
    <form id="composer" class="composer">
      <input id="composerInput" placeholder="сообщение сессии…" autocomplete="off">
      <button class="primary" type="submit">Отправить</button>
    </form>`;
  const box = $("messages");
  box.scrollTop = box.scrollHeight;
  $("closeChat").addEventListener("click", () => { state.sessionId = null; route(); });
  $("composer").addEventListener("submit", async (event) => {
    event.preventDefault();
    const input = $("composerInput");
    const content = input.value.trim();
    if (!content) return;
    input.value = "";
    try {
      await api(`/v1/sessions/${encodeURIComponent(sessionId)}/messages`, { method: "POST", body: JSON.stringify({ content }) });
      await loadAll();
    } catch (error) { fail(error.message); }
  });
  if (state.chatTimer) clearInterval(state.chatTimer);
  state.chatTimer = setInterval(() => {
    if (state.sessionId !== sessionId) { clearInterval(state.chatTimer); state.chatTimer = null; return; }
    renderChat(center).catch(() => {});
  }, 2500);
}

/* ── правая панель: доска / сессии / команда ───────────────────── */
async function loadPanelBacklog() {
  const board = boardOf(state.projectId);
  if (!board) { state.backlog = []; return; }
  try {
    const data = await api(`/v1/boards/${board.id}/cards?column=backlog`);
    state.backlog = data.cards || [];
  } catch (_) { state.backlog = []; }
}

function renderPanel() {
  const tabs = [
    ["board", "Доска"], ["goals", "Цели"], ["sessions", "Сессии"],
    ["team", "Команда"], ["files", "Файлы"], ["service", "Сервис"],
  ];
  $("panel").innerHTML = `
    <div class="panelTabs">${tabs.map(([id, label]) =>
      `<button class="tab ${state.tab === id ? "active" : ""}" data-tab="${id}">${label}</button>`).join("")}</div>
    <div class="panelBody" id="panelBody"></div>`;
  document.querySelectorAll("[data-tab]").forEach((button) =>
    button.addEventListener("click", () => { state.tab = button.dataset.tab; route(); }));
  if (state.tab === "board") renderPanelBoard();
  if (state.tab === "sessions") renderPanelSessions();
  if (state.tab === "team") loadPanelBacklog().then(renderPanelTeam).catch((error) => fail(error.message));
  if (state.tab === "files") renderPanelFiles("").catch((error) => fail(error.message));
  if (state.tab === "goals") renderPanelGoals().catch((error) => fail(error.message));
  if (state.tab === "service") renderPanelService().catch((error) => fail(error.message));
}

async function renderPanelBoard() {
  const board = boardOf(state.projectId);
  const body = $("panelBody");
  if (!board) { body.innerHTML = '<div class="empty">у проекта нет доски</div>'; return; }
  const data = await api(`/v1/boards/${board.id}`);
  const cards = data.cards || [];
  const busy = cards.filter((c) => WIP.has(c.column)).length;
  const blocked = cards.filter((card) => card.blocked_reason);
  const blockedBlock = blocked.length ? `
    <div class="ws" style="margin-bottom:8px">
      <div class="ws-head"><b>Заблокировано</b><span class="count">${blocked.length}</span></div>
      <div class="sessions" style="flex-direction:column;align-items:stretch;gap:4px">
        ${blocked.map((card) => `<div class="card" style="border-left-color:#ef4444">
          <div class="title">${esc(card.title)}</div>
          <div class="meta">${esc(card.blocked_reason)}</div>
          <div class="actions"><button class="small" data-release="${card.id}">снять блок</button></div>
        </div>`).join("")}
      </div>
    </div>` : "";
  body.innerHTML = `
    ${blockedBlock}
    <div class="row" style="margin-bottom:6px">
      <span class="muted" style="font-size:11px">WIP ${busy}/${board.wip_limit}</span>
      <span class="spacer"></span>
      <button class="small" id="claimBtn">Взять работу</button>
    </div>
    <div class="columns">${COLUMNS.map((column) => {
      const list = cards.filter((card) => card.column === column.id);
      return `<section class="col">
        <header><span class="dot" style="background:${column.color}"></span><span>${column.label}</span>
          <span style="margin-left:auto">${list.length}</span></header>
        <div class="cards">${list.map((card) => panelCard(card, column.color)).join("") || '<span class="muted" style="font-size:10px">пусто</span>'}</div>
      </section>`;
    }).join("")}</div>`;
  $("claimBtn").addEventListener("click", async () => {
    try {
      const result = await api(`/v1/boards/${board.id}/claim`, { method: "POST", body: JSON.stringify({ role: "worker", owner: "web" }) });
      if (!result || !result.card) fail("Свободной работы нет или WIP исчерпан");
      route();
    } catch (error) { fail(error.message); }
  });
  body.querySelectorAll("[data-move]").forEach((b) => b.addEventListener("click", async () => {
    try { await api(`/v1/cards/${b.dataset.card}/move`, { method: "POST", body: JSON.stringify({ to: b.dataset.to, actor: "web" }) }); route(); }
    catch (error) { fail(error.message); }
  }));
  body.querySelectorAll("[data-release]").forEach((b) => b.addEventListener("click", async () => {
    try { await api(`/v1/cards/${b.dataset.release}/release`, { method: "POST", body: JSON.stringify({ actor: "web" }) }); route(); }
    catch (error) { fail(error.message); }
  }));
  body.querySelectorAll("[data-nack]").forEach((b) => b.addEventListener("click", async () => {
    const reason = prompt("Причина возврата:") || "нужны правки";
    try { await api(`/v1/cards/${b.dataset.nack}/nack`, { method: "POST", body: JSON.stringify({ reason, actor: "web" }) }); route(); }
    catch (error) { fail(error.message); }
  }));
  body.querySelectorAll("[data-accept]").forEach((b) => b.addEventListener("click", async () => {
    try { await api(`/v1/cards/${b.dataset.card}/acceptance/${b.dataset.accept}/complete`, { method: "POST" }); route(); }
    catch (error) { fail(error.message); }
  }));
}

function panelCard(card, color) {
  const done = (card.acceptance || []).filter((a) => a.done).length;
  const total = (card.acceptance || []).length;
  const next = NEXT[card.column];
  const actions = [];
  if (next) actions.push(`<button class="small" data-card="${card.id}" data-move="${card.id}" data-to="${next[0]}">${next[1]}</button>`);
  if (WIP.has(card.column)) actions.push(`<button class="small" data-nack="${card.id}">NACK</button>`);
  (card.acceptance || []).forEach((item, index) => {
    if (!item.done) actions.push(`<button class="small" data-accept="${index}" data-card="${card.id}">✓ ${esc(String(item.text).slice(0, 24))}</button>`);
  });
  return `<article class="card" style="border-left-color:${color}">
    <div class="meta">${card.external_id ? `<span>#${esc(card.external_id)}</span>` : ""}
      ${card.role ? `<span class="pill line">${esc(card.role)}</span>` : ""}
      ${card.tokens ? `<span>${humanTokens(card.tokens)}</span>` : ""}</div>
    <div class="title">${esc(card.title)}</div>
    ${card.blocked_reason ? `<div class="meta" style="color:#f97316">${esc(card.blocked_reason)}</div>` : ""}
    ${total ? `<div class="bar"><i style="width:${(done / total) * 100}%"></i></div>` : ""}
    <div class="actions">${actions.join("")}</div></article>`;
}

function renderPanelSessions() {
  const sessions = sessionsOf(state.projectId);
  $("panelBody").innerHTML = `<div class="sessions" style="flex-direction:column;align-items:stretch">
    ${sessions.map((s) => {
      const st = s.activity || "idle";
      return `<a class="chip ${s.busy ? "busy" : ""}" href="#" data-session="${esc(s.id)}" style="justify-content:flex-start">
        <span class="dot" style="background:${COLORS[st]}"></span>${esc(s.name || s.id)}
        ${s.role ? `<span class="role">${esc(s.role)}</span>` : ""}
        <span class="spacer"></span><span class="muted" style="font-size:10px">${LABEL[st] || st}</span></a>`;
    }).join("") || '<span class="muted" style="font-size:12px">сессий нет</span>'}</div>`;
}

async function renderPanelTeam() {
  const teams = teamsOf(state.projectId);
  const body = $("panelBody");
  if (!teams.length) {
    body.innerHTML = `<div class="empty">У этого проекта нет команды.<br>
      <span class="muted" style="font-size:11px">Команда — это «кто делает работу»: у неё своя доска и свой лид.</span></div>`;
    return;
  }
  const team = teams[0];
  const [status, periods, meetings] = await Promise.all([
    api(`/v1/teams/${team.id}/status`),
    api(`/v1/teams/${team.id}/periods`),
    api(`/v1/teams/${team.id}/meetings?open_only=true`),
  ]);
  const columns = status.columns || {};
  const requests = status.requests || [];
  const active = (periods.periods || []).find((p) => p.state !== "closed");

  const columnLabels = {
    backlog: "бэклог", ready: "в очереди", "in-progress": "в работе", "in-review": "на ревью",
    testing: "на тестах", "ready-to-merge": "к слиянию", merged: "влито", blocked: "заблокировано",
  };
  const summary = Object.entries(columns)
    .filter(([, value]) => value)
    .map(([key, value]) => `${columnLabels[key] || key}: ${value}`)
    .join(" · ");

  body.innerHTML = `
    <section class="ws" style="margin-bottom:10px">
      <div class="ws-head"><b>${esc(team.name)}</b><span class="count">доска команды</span></div>
      <div class="sessions" style="font-size:12px">${summary || '<span class="muted">на доске пусто</span>'}</div>
    </section>

    <section class="ws" style="margin-bottom:10px">
      <div class="ws-head"><b>Просят другие команды</b><span class="count">${requests.length}</span></div>
      <div class="sessions" style="flex-direction:column;align-items:stretch;gap:8px">
        <div class="muted" style="font-size:11px">Заявка — это запрос на работу от другой команды.
          Принять = поставить карточку на свою доску.</div>
        ${requests.map((r) => `<div class="card">
          <div class="meta"><span class="pill line">${esc(r.from)}</span></div>
          <div class="title">${esc(r.title)}</div>
          ${r.body ? `<div class="meta">${esc(String(r.body).slice(0, 120))}</div>` : ""}
          <div class="actions">
            <button class="small primary" data-accept-req="${r.id}">принять в работу</button>
            <button class="small" data-reject-req="${r.id}">отклонить</button>
          </div></div>`).join("") || '<span class="muted" style="font-size:11px">заявок нет</span>'}
      </div>
    </section>

    <section class="ws" style="margin-bottom:10px">
      <div class="ws-head"><b>${active ? "План на неделю" : "Что делаем на этой неделе"}</b>
        <span class="count">${active ? (active.cards || []).length + " карточек" : "не выбрано"}</span></div>
      <div class="sessions" style="flex-direction:column;align-items:stretch;gap:8px">
        <div class="muted" style="font-size:11px">Отметь из бэклога то, что команда будет делать на этой неделе —
          только отмеченное попадает в очередь исполнителей.</div>
        ${(state.backlog || []).length ? (state.backlog || []).map((card) =>
          `<label class="meta" style="display:flex;gap:8px;align-items:center">
            <input type="checkbox" data-plan-card="${card.id}"> ${esc(card.title)}</label>`).join("")
          : '<span class="muted" style="font-size:11px">в бэклоге пусто</span>'}
        ${active
          ? `<button class="small" id="closePeriodBtn" data-period="${active.id}">закрыть неделю и посмотреть итог</button>`
          : ((state.backlog || []).length ? `<button class="small primary" id="planBtn">взять выбранные на неделю</button>` : "")}
      </div>
    </section>

    <section class="ws">
      <div class="ws-head"><b>Встречи</b><span class="count">${(meetings.meetings || []).length}</span></div>
      <div class="sessions" style="flex-direction:column;align-items:stretch;gap:8px">
        <div class="muted" style="font-size:11px">Разбор блокеров и прогресса. Встречу нельзя закрыть без решения —
          иначе это просто разговор.</div>
        ${(meetings.meetings || []).map((m) => `<div class="card">
          <div class="meta"><span class="pill line">${esc(m.kind)}</span><span>идёт</span></div>
          <div class="title">${esc((m.agenda || []).join(" · ") || "без повестки")}</div>
          <div class="actions"><button class="small" data-close-meeting="${m.id}">закрыть с решением</button></div>
        </div>`).join("") || '<span class="muted" style="font-size:11px">встреч нет</span>'}
        <button class="small" id="newMeetingBtn">открыть встречу</button>
      </div>
    </section>`;

  body.querySelectorAll("[data-accept-req]").forEach((b) => b.addEventListener("click", async () => {
    try {
      await api(`/v1/teams/${team.id}/requests/${b.dataset.acceptReq}/decide`, {
        method: "POST",
        body: JSON.stringify({ action: "accept", acceptance: ["сделано и проверено"], role: "worker" }),
      });
      route();
    } catch (error) { fail(error.message); }
  }));
  body.querySelectorAll("[data-reject-req]").forEach((b) => b.addEventListener("click", async () => {
    const reason = prompt("Причина отказа:") || "отклонено";
    try {
      await api(`/v1/teams/${team.id}/requests/${b.dataset.rejectReq}/decide`, {
        method: "POST",
        body: JSON.stringify({ action: "reject", reason }),
      });
      route();
    } catch (error) { fail(error.message); }
  }));
  const planBtn = $("planBtn");
  if (planBtn) planBtn.addEventListener("click", async () => {
    const cards = Array.from(document.querySelectorAll("[data-plan-card]:checked")).map((el) => el.dataset.planCard);
    if (!cards.length) { fail("Отметь карточки из бэклога"); return; }
    try {
      let period = active;
      if (!period) {
        period = (await api(`/v1/teams/${team.id}/periods`, {
          method: "POST",
          body: JSON.stringify({ name: "неделя", days: 7 }),
        })).period;
      }
      await api(`/v1/periods/${period.id}/plan`, { method: "POST", body: JSON.stringify({ cards }) });
      route();
    } catch (error) { fail(error.message); }
  });
  const closePeriodBtn = $("closePeriodBtn");
  if (closePeriodBtn) closePeriodBtn.addEventListener("click", async () => {
    try {
      const report = await api(`/v1/periods/${closePeriodBtn.dataset.period}/close`, { method: "POST" });
      fail(`Итог недели: взято ${report.planned}, влито ${report.done}, перенесено ${report.carry_over}`);
      route();
    } catch (error) { fail(error.message); }
  });
  const newMeetingBtn = $("newMeetingBtn");
  if (newMeetingBtn) newMeetingBtn.addEventListener("click", async () => {
    try {
      await api(`/v1/teams/${team.id}/meetings`, {
        method: "POST",
        body: JSON.stringify({ kind: "daily", agenda: ["блокеры", "прогресс"] }),
      });
      route();
    } catch (error) { fail(error.message); }
  });
  body.querySelectorAll("[data-close-meeting]").forEach((b) => b.addEventListener("click", async () => {
    const text = prompt("Решение встречи:");
    if (!text) return;
    try {
      await api(`/v1/meetings/${b.dataset.closeMeeting}/close`, {
        method: "POST",
        body: JSON.stringify({ decisions: [{ kind: "decision", text }], minutes: "" }),
      });
      route();
    } catch (error) { fail(error.message); }
  }));
}

/* ── правая панель: цели проекта ───────────────────────────────── */
const GOAL_STATE = {
  draft: "черновик", approved: "утверждена", started: "в работе",
  paused: "пауза", stopped: "остановлена", completed: "завершена",
};

async function renderPanelGoals() {
  const body = $("panelBody");
  const project = projectOf(state.projectId);
  if (!project) { body.innerHTML = '<div class="empty">Выбери проект</div>'; return; }
  const data = await api(`/v1/goals?workspace_id=${encodeURIComponent(project.id)}`);
  const goals = data.goals || [];
  body.innerHTML = `
    <div class="sessions" style="flex-direction:column;align-items:stretch;gap:8px">
      <div class="muted" style="font-size:11px">Цель — это «чего хотим». Работа начинается только после
        утверждения версии и команды «ПОЕХАЛИ»; остановить можно в любой момент стоп-краном.</div>
      ${goals.map((goal) => {
        const version = goal.versions && goal.versions.length ? goal.versions[goal.versions.length - 1].version : 1;
        const plan = (goal.plan || []).length;
        const status = GOAL_STATE[goal.status] || goal.status;
        const actions = [];
        if (goal.status === "draft") actions.push(`<button class="small primary" data-approve="${goal.id}" data-version="${version}">утвердить v${version}</button>`);
        if (goal.status === "approved") actions.push(`<button class="small primary" data-start="${goal.id}">ПОЕХАЛИ</button>`);
        if (goal.status === "started") {
          actions.push(`<button class="small" data-pause="${goal.id}">пауза</button>`);
          actions.push(`<button class="small" data-stop="${goal.id}">стоп-кран</button>`);
        }
        if (goal.status === "paused") {
          actions.push(`<button class="small" data-start="${goal.id}">продолжить</button>`);
          actions.push(`<button class="small" data-stop="${goal.id}">стоп-кран</button>`);
        }
        return `<div class="card">
          <div class="meta"><span class="pill line">${esc(status)}</span>
            <span>v${version}</span>${plan ? `<span>план: ${plan}</span>` : ""}</div>
          <div class="title">${esc(goal.title)}</div>
          <div class="actions">${actions.join("")}</div>
        </div>`;
      }).join("") || '<span class="muted" style="font-size:11px">целей нет</span>'}
      ${goals.length ? "" : `<div class="muted" style="font-size:11px">Создать цель: POST /v1/goals {workspace_id, title, objective}</div>`}
    </div>`;

  const act = async (path, options) => {
    try { await api(path, options); route(); } catch (error) { fail(error.message); }
  };
  body.querySelectorAll("[data-approve]").forEach((button) => button.addEventListener("click", () =>
    act(`/v1/goals/${button.dataset.approve}/approve`, { method: "POST", body: JSON.stringify({ version: Number(button.dataset.version) }) })));
  body.querySelectorAll("[data-start]").forEach((button) => button.addEventListener("click", () =>
    act(`/v1/goals/${button.dataset.start}/start`, { method: "POST" })));
  body.querySelectorAll("[data-pause]").forEach((button) => button.addEventListener("click", () =>
    act(`/v1/goals/${button.dataset.pause}/pause`, { method: "POST" })));
  body.querySelectorAll("[data-stop]").forEach((button) => button.addEventListener("click", () =>
    act(`/v1/goals/${button.dataset.stop}/stop`, { method: "POST", body: JSON.stringify({ reason: "стоп-кран из клиента" }) })));
}

/* ── правая панель: сервис (здоровье, инциденты, бюджет, доставки) ── */
const COMPONENT_LABEL = {
  llm: "модель", db: "память", disk: "диск", budget: "бюджет", notify: "уведомления",
};
const COMPONENT_STATE = {
  ok: "в порядке", unconfigured: "не настроено", off: "выключено",
  degraded: "деградация", down: "недоступно",
  soft: "мягкий порог", warn: "высокий расход", hard: "лимит исчерпан",
};
const SEVERITY = { critical: "критично", warning: "внимание", info: "инфо" };

async function renderPanelService() {
  const body = $("panelBody");
  const [health, budget, incidents, deliveries] = await Promise.all([
    api("/v1/health"),
    api("/v1/budget"),
    api("/v1/incidents"),
    api("/v1/notifications/deliveries?limit=10"),
  ]);
  const components = health.components || {};
  const open = (incidents.incidents || []).filter((item) => item.status !== "resolved");
  const sent = (deliveries.deliveries || []).length;

  body.innerHTML = `
    <section class="ws" style="margin-bottom:10px">
      <div class="ws-head"><b>Сервис</b><span class="count">${esc(health.status || "?")}</span></div>
      <div class="sessions" style="flex-wrap:wrap;gap:4px">
        ${Object.entries(components).map(([key, value]) => {
          const state = value.state || "?";
          const good = state === "ok" || state === "off";
          return `<span class="board-pill" style="color:${good ? "var(--muted)" : "#f59e0b"}">
            ${esc(COMPONENT_LABEL[key] || key)}: ${esc(COMPONENT_STATE[state] || state)}</span>`;
        }).join("")}
      </div>
    </section>

    <section class="ws" style="margin-bottom:10px">
      <div class="ws-head"><b>Бюджет токенов</b>
        <span class="count">${esc(COMPONENT_STATE[budget.level] || budget.level || "?")}</span></div>
      <div class="sessions" style="font-size:11.5px">
        израсходовано ${budget.used_tokens || 0} из ${budget.limit_tokens || "∞"}
        ${budget.limit_tokens ? "· пороги 70% / 90% / 100%" : "· без ограничения"}
      </div>
    </section>

    <section class="ws" style="margin-bottom:10px">
      <div class="ws-head"><b>Инциденты</b><span class="count">${open.length} открытых</span></div>
      <div class="sessions" style="flex-direction:column;align-items:stretch;gap:6px">
        ${open.map((item) => `<div class="card" style="border-left-color:${
          item.severity === "critical" ? "#ef4444" : "#f59e0b"
        }">
          <div class="meta"><span class="pill line">${esc(SEVERITY[item.severity] || item.severity)}</span>
            <span>повторов: ${item.occurrences || 1}</span></div>
          <div class="title">${esc(item.title)}</div>
          <div class="meta">${esc(String(item.detail || "").slice(0, 140))}</div>
          <div class="actions">
            <button class="small" data-ack="${esc(item.id)}">принял</button>
            <button class="small" data-resolve="${esc(item.id)}">решён</button>
          </div>
        </div>`).join("") || '<span class="muted" style="font-size:11px">открытых инцидентов нет</span>'}
      </div>
    </section>

    <section class="ws">
      <div class="ws-head"><b>Доставки уведомлений</b><span class="count">${sent}</span></div>
      <div class="sessions" style="flex-direction:column;align-items:stretch;gap:2px">
        ${(deliveries.deliveries || []).map((item) => `<div class="sessRow" style="padding:3px 6px">
          <span class="sessName">${esc(item.incident_id)}</span>
          <span class="sessRole">${esc(item.status)}</span></div>`).join("")
          || '<span class="muted" style="font-size:11px">доставок не было — добавьте канал через API</span>'}
      </div>
    </section>`;

  const act = async (path) => {
    try { await api(path, { method: "POST" }); route(); } catch (error) { fail(error.message); }
  };
  body.querySelectorAll("[data-ack]").forEach((button) =>
    button.addEventListener("click", () => act(`/v1/incidents/${button.dataset.ack}/ack`)));
  body.querySelectorAll("[data-resolve]").forEach((button) =>
    button.addEventListener("click", () => act(`/v1/incidents/${button.dataset.resolve}/resolve`)));
}

/* ── правая панель: файлы проекта ──────────────────────────────── */
async function renderPanelFiles(path) {
  const body = $("panelBody");
  const project = projectOf(state.projectId);
  if (!project) { body.innerHTML = '<div class="empty">Выбери проект</div>'; return; }
  const query = `/v1/files?workspace_id=${encodeURIComponent(project.id)}${path ? `&path=${encodeURIComponent(path)}` : ""}`;
  const data = await api(query);
  const entries = data.entries || [];
  const parent = path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "";
  const human = (size) => size >= 1024 ? Math.round(size / 1024) + " КБ" : size + " Б";
  body.innerHTML = `
    <div class="row" style="margin-bottom:6px">
      <a href="#" id="filesUp" class="muted" style="font-size:11px">${path ? "← " + esc(path) : "корень проекта"}</a>
    </div>
    <div class="sessions" style="flex-direction:column;align-items:stretch;gap:2px">
      ${entries.map((entry) => entry.is_dir
        ? `<a href="#" class="sessRow" data-dir="${esc(entry.path)}" style="padding:4px 6px">
             <span class="sessName">📁 ${esc(entry.name)}</span></a>`
        : `<div class="sessRow" style="padding:4px 6px">
             <span class="sessName">${esc(entry.name)}</span>
             <span class="sessRole">${human(entry.size)}</span></div>`).join("")
        || '<span class="muted" style="font-size:11px">пусто</span>'}
    </div>`;
  body.querySelectorAll("[data-dir]").forEach((link) => link.addEventListener("click", (event) => {
    event.preventDefault();
    renderPanelFiles(link.dataset.dir).catch((error) => fail(error.message));
  }));
  const up = $("filesUp");
  if (up) up.addEventListener("click", (event) => {
    event.preventDefault();
    renderPanelFiles(path === "" ? "" : parent).catch((error) => fail(error.message));
  });
}

/* ── поток и маршрутизация ─────────────────────────────────────── */
function applyStream(data) {
  state.overview = data;
  state.sessionsByProject = {};
  for (const group of data.workspaces || []) state.sessionsByProject[group.id] = group.sessions || [];
  if (!state.sessionId) { renderSidebar(); renderCenter().catch(() => {}); }
  else renderSidebar();
  if (state.tab === "sessions") renderPanelSessions();
}

async function connectStream() {
  if (state.stream) { state.stream.abort(); state.stream = null; }
  if (!token()) { showToken(""); return; }
  const controller = new AbortController();
  state.stream = controller;
  try {
    const response = await fetch("/v1/overview/events", { headers: { authorization: "Bearer " + token() }, signal: controller.signal });
    if (response.status === 401) { showToken("Токен не принят: bin/dsh-board.sh token"); return; }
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
        try { applyStream(JSON.parse(line.slice(6))); } catch (_) {}
      }
    }
    setLive(false, "поток закрыт");
  } catch (error) {
    if (controller.signal.aborted) return;
    setLive(false, "опрос");
    setInterval(() => loadAll().catch(() => {}), 4000);
  }
}

function route() {
  const raw = (location.hash || "").slice(1);
  const [name, arg] = raw.split("/");
  if (name === "session" && arg) state.sessionId = decodeURIComponent(arg);
  if (name === "board") state.tab = "board";
  if (name === "sessions") state.tab = "sessions";
  if (name === "team") state.tab = "team";
  if (name === "files") state.tab = "files";
  if (name === "goals") state.tab = "goals";
  if (name === "service") state.tab = "service";
  fail("");
  renderSidebar();
  renderCenter().catch((error) => fail(error.message));
  renderPanel();
}

document.addEventListener("click", (event) => {
  const projectLink = event.target.closest("[data-project]");
  if (projectLink) {
    event.preventDefault();
    state.projectId = projectLink.dataset.project;
    state.sessionId = null;
    route();
    return;
  }
  const sessionLink = event.target.closest("[data-session]");
  if (sessionLink) {
    event.preventDefault();
    state.sessionId = sessionLink.dataset.session;
    const owner = state.projects.find((p) => sessionsOf(p.id).some((s) => s.id === state.sessionId));
    if (owner) state.projectId = owner.id;
    location.hash = "#session/" + encodeURIComponent(state.sessionId);
    route();
  }
});

$("tokenSave").addEventListener("click", () => {
  const value = $("tokenInput").value.trim();
  if (!value) return;
  localStorage.setItem(TOKEN_KEY, value);
  $("token").style.display = "none";
  fail("");
  connectStream();
  loadAll().then(route).catch((error) => fail(error.message));
});
$("refresh").addEventListener("click", () => loadAll().then(route).catch((error) => fail(error.message)));
window.addEventListener("hashchange", route);

if (!token()) showToken(""); else { connectStream(); loadAll().then(route).catch((error) => fail(error.message)); }
