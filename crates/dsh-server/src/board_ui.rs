//! Встроенная HTML-доска канбана (`GET /board`).
//!
//! Одна самодостаточная страница без сборки и внешних зависимостей: тянет `/v1/boards` и
//! `/v1/boards/{id}`, рисует колонки и позволяет двигать карточки кнопками. Это первый кирпич
//! веб-клиента (M10): тот же протокол, что у будущего SPA, но без тулчейна.
//!
//! Токен не встраивается в страницу: он спрашивается у человека и хранится в `localStorage`.

/// HTML-страница доски.
pub const BOARD_PAGE: &str = r##"<!doctype html>
<html lang="ru">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>DSH — доска</title>
<style>
  :root { --bg: #17181c; --panel: #1c1e23; --line: rgba(255,255,255,.09); --text: #e6e8eb; --muted: rgba(230,232,235,.6); }
  * { box-sizing: border-box; }
  html, body { margin: 0; height: 100%; }
  body { background: var(--bg); color: var(--text); font: 12px/1.45 -apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, sans-serif; }
  header { display: flex; align-items: center; gap: 10px; padding: 8px 12px; border-bottom: 1px solid var(--line); }
  header h1 { font-size: 13px; font-weight: 600; margin: 0; letter-spacing: .02em; }
  .boardName { color: var(--muted); font-size: 11px; }
  select, button { font: inherit; color: inherit; background: transparent; border: 1px solid var(--line); border-radius: 6px; padding: 3px 8px; }
  button { cursor: pointer; }
  button:hover { border-color: rgba(255,255,255,.25); }
  button.primary { background: #2b5fd9; border-color: #2b5fd9; color: #fff; }
  .spacer { flex: 1; }
  .wip { font-size: 11px; color: var(--muted); }
  .wip b { color: #22c55e; font-variant-numeric: tabular-nums; }
  .wip b.full { color: #ef4444; }
  main { display: flex; gap: 8px; padding: 8px; align-items: flex-start; overflow-x: auto; height: calc(100% - 44px); }
  .col { flex: 0 0 auto; width: 232px; max-height: 100%; display: flex; flex-direction: column;
         border: 1px solid var(--line); border-radius: 10px; background: rgba(255,255,255,.04); overflow: hidden; }
  .col > header { display: flex; align-items: center; gap: 6px; padding: 6px 8px; border-bottom: 1px solid var(--line);
                  font-size: 11px; letter-spacing: .04em; text-transform: uppercase; opacity: .85; }
  .dot { width: 8px; height: 8px; border-radius: 50%; flex: 0 0 auto; }
  .count { margin-left: auto; opacity: .6; font-variant-numeric: tabular-nums; }
  .cards { display: flex; flex-direction: column; gap: 6px; padding: 6px; overflow-y: auto; min-height: 40px; }
  .card { display: flex; flex-direction: column; gap: 3px; padding: 6px 8px; border: 1px solid var(--line);
          border-left: 3px solid var(--line); border-radius: 8px; background: rgba(255,255,255,.05); }
  .row { display: flex; align-items: center; gap: 6px; }
  .id { opacity: .6; font-size: 11px; font-variant-numeric: tabular-nums; }
  .pill { font-size: 10px; padding: 1px 5px; border-radius: 999px; background: rgba(255,255,255,.14); opacity: .85; white-space: nowrap; }
  .pill.line { background: transparent; border: 1px solid var(--line); }
  .title { font-size: 12px; font-weight: 500; word-break: break-word; }
  .meta { font-size: 10px; opacity: .6; word-break: break-all; }
  .note { font-size: 10px; color: #f97316; word-break: break-word; }
  .bar { height: 3px; background: rgba(255,255,255,.12); border-radius: 2px; overflow: hidden; }
  .bar > i { display: block; height: 100%; background: #22c55e; }
  .actions { display: flex; gap: 6px; flex-wrap: wrap; margin-top: 2px; }
  .actions button { font-size: 10px; padding: 2px 6px; }
  .empty { font-size: 10px; opacity: .35; padding: 2px; }
  footer { padding: 6px 12px; font-size: 10px; color: var(--muted); }
  #error { display: none; margin: 8px 12px; padding: 8px 10px; border-radius: 8px; background: #2a1b1b; border: 1px solid #5a2b2b; color: #ffb4b4; white-space: pre-wrap; }
</style>
</head>
<body>
<header>
  <h1>Канбан</h1>
  <span class="boardName" id="boardName">—</span>
  <select id="boards" title="Доска"></select>
  <span class="spacer"></span>
  <span class="wip">WIP <b id="wip">0</b>/<span id="wipLimit">–</span></span>
  <button id="import" title="Импортировать .kanban/tasks|cards/*.md">Импорт</button>
  <button id="reload" title="Обновить">⟳</button>
  <button id="claim" class="primary">Взять работу</button>
</header>
<div id="error"></div>
<div id="tokenBox" style="display:none; margin:10px 12px; padding:10px; border:1px solid var(--line); border-radius:8px;">
  <div id="tokenHint" style="font-size:12px; margin-bottom:6px; opacity:.8"></div>
  <input id="tokenInput" placeholder="токен демона" style="width:min(420px,70%); background:#12141a; border:1px solid var(--line); border-radius:6px; padding:4px 8px; color:inherit;">
  <button id="tokenSave">Сохранить</button>
</div>
<main id="columns"></main>
<footer>Данные — живой API демона. Токен хранится только в этом браузере.</footer>
<script>
const TOKEN_KEY = "dsh.token";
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
const NEXT = {
  backlog: ["ready", "→ в очередь"],
  ready: ["in-progress", "взять"],
  "in-progress": ["in-review", "на ревью"],
  "in-review": ["testing", "на тесты"],
  testing: ["ready-to-merge", "к слиянию"],
  "ready-to-merge": ["merged", "влить"],
};
const WIP = new Set(["in-progress", "in-review", "testing", "ready-to-merge"]);
let state = { boards: [], boardId: null, board: null, cards: [] };

function token() {
  return localStorage.getItem(TOKEN_KEY) || "";
}

function askToken(message) {
  const box = document.getElementById("tokenBox");
  box.style.display = "block";
  document.getElementById("tokenHint").textContent = message ||
    "Доска не видит токен. Скопируй его из <data_dir>/server/token и вставь сюда.";
}

function saveToken() {
  const value = document.getElementById("tokenInput").value.trim();
  if (!value) return;
  localStorage.setItem(TOKEN_KEY, value);
  document.getElementById("tokenBox").style.display = "none";
  loadBoards().catch((error) => fail(error.message));
}

function fail(message) {
  const box = document.getElementById("error");
  box.textContent = message || "";
  box.style.display = message ? "block" : "none";
}

function humanTokens(value) {
  const num = Number(value) || 0;
  if (num >= 1e9) return (num / 1e9).toFixed(1).replace(".", ",") + "G";
  if (num >= 1e6) return (num / 1e6).toFixed(1).replace(".", ",") + "M";
  if (num >= 1e3) return Math.round(num / 1e3) + "k";
  return String(num);
}

function escapeHtml(value) {
  return String(value ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
}

async function api(path, options = {}) {
  const response = await fetch(path, {
    ...options,
    headers: { authorization: "Bearer " + token(), "content-type": "application/json", ...(options.headers || {}) },
  });
  if (response.status === 401) {
    localStorage.removeItem(TOKEN_KEY);
    askToken("Токен не принят или его нет.");
    throw new Error("нет доступа: вставь токен демона");
  }
  if (!response.ok) {
    let detail = response.status + " " + response.statusText;
    try { const body = await response.json(); detail = body.detail || body.title || detail; } catch (_) {}
    throw new Error(detail);
  }
  return response.status === 204 ? null : response.json();
}

async function loadBoards() {
  const data = await api("/v1/boards");
  state.boards = data.boards || [];
  const select = document.getElementById("boards");
  select.innerHTML = state.boards.map((b) => `<option value="${b.id}">${escapeHtml(b.name)}</option>`).join("");
  if (!state.boards.length) {
    fail("Досок нет. Создай доску: POST /v1/boards {\"workspace_id\":\"ws\",\"name\":\"проект\"} — или нажми «Импорт» после создания.");
    return;
  }
  state.boardId = state.boardId && state.boards.some((b) => b.id === state.boardId) ? state.boardId : state.boards[0].id;
  select.value = state.boardId;
  await loadBoard();
}

async function loadBoard() {
  if (!state.boardId) return;
  const data = await api("/v1/boards/" + state.boardId);
  state.board = data.board;
  state.cards = data.cards || [];
  render();
}

function cardHtml(card, color) {
  const busy = WIP.has(card.column);
  const done = card.acceptance.filter((a) => a.done).length;
  const total = card.acceptance.length;
  const ext = card.external_id ? "#" + escapeHtml(card.external_id) : "";
  const next = NEXT[card.column];
  const actions = [];
  if (next) actions.push(`<button data-move="${card.id}" data-to="${next[0]}" title="переместить">${next[1]}</button>`);
  if (busy) actions.push(`<button data-nack="${card.id}" title="вернуть с причиной">NACK</button>`);
  if (card.column === "blocked") actions.push(`<button data-move="${card.id}" data-to="backlog" title="вернуть в бэклог">в бэклог</button>`);
  const chips = card.acceptance
    .map((a, i) => (a.done ? "" : `<button data-accept="${i}" data-card="${card.id}" title="закрыть критерий">✓ ${escapeHtml(a.text).slice(0, 40)}</button>`))
    .join("");
  return `<article class="card" style="border-left-color:${color}">
    <div class="row">
      ${ext ? `<span class="id">${ext}</span>` : ""}
      <span class="pill">${escapeHtml(card.column)}</span>
      ${card.role ? `<span class="pill line">${escapeHtml(card.role)}</span>` : ""}
      ${card.owner ? `<span class="pill line" title="${escapeHtml(card.owner)}">${escapeHtml(String(card.owner).slice(0, 14))}</span>` : ""}
      <span class="spacer"></span>
      <span class="meta">v${card.version}</span>
    </div>
    <div class="title">${escapeHtml(card.title)}</div>
    ${card.branch ? `<div class="meta">${escapeHtml(card.branch)}</div>` : ""}
    ${card.tokens ? `<div class="meta" title="${card.tokens}">токенов: ${humanTokens(card.tokens)}</div>` : ""}
    ${card.blocked_reason ? `<div class="note">${escapeHtml(card.blocked_reason)}</div>` : ""}
    ${card.note ? `<div class="note" title="${escapeHtml(card.note)}">${escapeHtml(String(card.note).slice(0, 120))}</div>` : ""}
    ${total ? `<div class="bar" title="${done} из ${total}"><i style="width:${(done / total) * 100}%"></i></div>` : ""}
    <div class="actions">${actions.join("")}${chips}</div>
  </article>`;
}

function render() {
  const busy = state.cards.filter((c) => WIP.has(c.column)).length;
  const limit = state.board ? state.board.wip_limit : 0;
  const wip = document.getElementById("wip");
  wip.textContent = String(busy);
  wip.className = limit && busy >= limit ? "full" : "";
  document.getElementById("wipLimit").textContent = String(limit || "–");
  document.getElementById("boardName").textContent =
    (state.board ? state.board.name : "—") + " · " + state.cards.length + " карточек";

  document.getElementById("columns").innerHTML = COLUMNS.map((column) => {
    const cards = state.cards.filter((card) => card.column === column.id);
    return `<section class="col">
      <header><span class="dot" style="background:${column.color}"></span><span>${column.label}</span><span class="count">${cards.length}</span></header>
      <div class="cards">${cards.map((card) => cardHtml(card, column.color)).join("") || '<div class="empty">пусто</div>'}</div>
    </section>`;
  }).join("");

  document.querySelectorAll("button[data-move]").forEach((b) =>
    b.addEventListener("click", () => move(b.dataset.move, b.dataset.to)));
  document.querySelectorAll("button[data-accept]").forEach((b) =>
    b.addEventListener("click", () => accept(b.dataset.card, Number(b.dataset.accept))));
  document.querySelectorAll("button[data-nack]").forEach((b) =>
    b.addEventListener("click", () => nack(b.dataset.nack)));
}

async function move(cardId, to) {
  try { fail(""); await api(`/v1/cards/${cardId}/move`, { method: "POST", body: JSON.stringify({ to, actor: "board-ui" }) }); await loadBoard(); }
  catch (error) { fail(error.message); }
}

async function accept(cardId, position) {
  try { fail(""); await api(`/v1/cards/${cardId}/acceptance/${position}/complete`, { method: "POST" }); await loadBoard(); }
  catch (error) { fail(error.message); }
}

async function nack(cardId) {
  const reason = prompt("Причина возврата:") || "нужны правки";
  try { fail(""); await api(`/v1/cards/${cardId}/nack`, { method: "POST", body: JSON.stringify({ reason, actor: "board-ui" }) }); await loadBoard(); }
  catch (error) { fail(error.message); }
}

async function claim() {
  try {
    fail("");
    const result = await api(`/v1/boards/${state.boardId}/claim`, { method: "POST", body: JSON.stringify({ role: "worker", owner: "board-ui" }) });
    if (!result || !result.card) fail("Свободной работы нет или WIP-лимит исчерпан");
    await loadBoard();
  } catch (error) { fail(error.message); }
}

async function importCards() {
  const path = prompt("Каталог карточек (.kanban или его родитель):");
  if (!path) return;
  try {
    fail("");
    const result = await api(`/v1/boards/${state.boardId}/import`, { method: "POST", body: JSON.stringify({ path }) });
    fail(`Импорт: создано ${result.imported}, уже было ${result.skipped}, ошибок ${result.failed}`);
    await loadBoard();
  } catch (error) { fail(error.message); }
}

document.getElementById("boards").addEventListener("change", async (event) => {
  state.boardId = event.target.value;
  await loadBoard().catch((error) => fail(error.message));
});
document.getElementById("reload").addEventListener("click", () => loadBoards().catch((error) => fail(error.message)));
document.getElementById("claim").addEventListener("click", claim);
document.getElementById("import").addEventListener("click", importCards);
document.getElementById("tokenSave").addEventListener("click", saveToken);
loadBoards().catch((error) => fail(error.message));
setInterval(() => loadBoard().catch(() => {}), 5000);
</script>
</body>
</html>
"##;
