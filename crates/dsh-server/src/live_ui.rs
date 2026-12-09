//! Мобильная страница «кто работает сейчас» (`GET /live`) — K-059.
//!
//! Одна самодостаточная страница: тянет `/v1/overview` и поток `/v1/overview/events` через `fetch`
//! с `Authorization` (заголовок, а не query — токен не попадает в URL и логи).
//! Раскладка рассчитана на телефон: крупные числа, вертикальные карточки воркспейсов.

/// HTML-страница обзора.
pub const LIVE_PAGE: &str = r##"<!doctype html>
<html lang="ru">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<title>DSH — кто работает</title>
<style>
  :root { --bg:#0f1115; --panel:#171a21; --line:rgba(255,255,255,.09); --text:#e6e9ef; --muted:#8b93a1;
          --run:#3b82f6; --think:#a855f7; --edit:#f59e0b; --done:#22c55e; --idle:#64748b; --bad:#ef4444; }
  * { box-sizing: border-box; }
  body { margin:0; background:var(--bg); color:var(--text);
         font:15px/1.45 -apple-system, "Segoe UI", Roboto, sans-serif; padding-bottom: 24px; }
  header { position:sticky; top:0; z-index:5; background:var(--bg); border-bottom:1px solid var(--line);
           padding:10px 14px; display:flex; align-items:center; gap:10px; }
  header h1 { font-size:15px; margin:0; font-weight:600; }
  .spacer { flex:1; }
  .dotline { display:flex; align-items:center; gap:6px; font-size:12px; color:var(--muted); }
  .dot { width:8px; height:8px; border-radius:50%; display:inline-block; }
  .totals { display:grid; grid-template-columns:repeat(4, 1fr); gap:8px; padding:12px 14px 4px; }
  .total { background:var(--panel); border:1px solid var(--line); border-radius:12px; padding:10px 8px; text-align:center; }
  .total b { display:block; font-size:24px; line-height:1.1; font-variant-numeric:tabular-nums; }
  .total span { font-size:11px; color:var(--muted); }
  .ws { margin:12px 14px 0; background:var(--panel); border:1px solid var(--line); border-radius:14px; overflow:hidden; }
  .wsHead { display:flex; align-items:baseline; gap:8px; padding:10px 12px; border-bottom:1px solid var(--line); }
  .wsHead b { font-size:14px; }
  .wsHead span { font-size:11px; color:var(--muted); overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }
  .wsHead .count { margin-left:auto; font-size:12px; color:var(--muted); font-variant-numeric:tabular-nums; }
  .rows { padding:8px 10px 12px; display:flex; flex-direction:column; gap:6px; }
  .s { display:flex; align-items:center; gap:8px; padding:8px 10px; border:1px solid var(--line);
       border-radius:10px; background:rgba(255,255,255,.03); }
  .s .name { font-size:13px; font-weight:500; }
  .s .role { font-size:10px; color:var(--muted); border:1px solid var(--line); border-radius:999px; padding:1px 6px; }
  .s .state { margin-left:auto; font-size:11px; padding:2px 8px; border-radius:999px; color:#0b0d12; font-weight:600; }
  .s.working { border-color:rgba(59,130,246,.45); }
  .empty { padding:10px 12px; font-size:12px; color:var(--muted); }
  .boards { display:flex; gap:6px; flex-wrap:wrap; padding:0 12px 12px; }
  .board { font-size:11px; color:var(--muted); border:1px solid var(--line); border-radius:999px; padding:2px 8px; }
  footer { padding:14px; font-size:11px; color:var(--muted); display:flex; gap:10px; align-items:center; }
  #tok { display:none; margin:12px 14px; padding:10px; border:1px solid var(--line); border-radius:12px; }
  #tok input { width:100%; box-sizing:border-box; background:#12141a; color:inherit; border:1px solid var(--line);
               border-radius:8px; padding:8px 10px; font:inherit; margin-bottom:8px; }
  #err { display:none; margin:10px 14px; padding:10px; border-radius:10px; background:#2a1b1b;
         border:1px solid #5a2b2b; color:#ffb4b4; font-size:12px; }
  @media (min-width: 720px) { .totals { grid-template-columns:repeat(6, 1fr); } body { max-width: 900px; margin: 0 auto; } }
</style>
</head>
<body>
<header>
  <h1>DSH · кто работает</h1>
  <span class="spacer"></span>
  <span class="dotline"><span class="dot" id="liveDot" style="background:var(--idle)"></span><span id="liveText">нет связи</span></span>
</header>

<div class="totals">
  <div class="total"><b id="cWorking">–</b><span>работают</span></div>
  <div class="total"><b id="cThinking">–</b><span>думают</span></div>
  <div class="total"><b id="cRunning">–</b><span>инструменты</span></div>
  <div class="total"><b id="cEditing">–</b><span>правят файлы</span></div>
  <div class="total"><b id="cDone">–</b><span>завершили</span></div>
  <div class="total"><b id="cIdle">–</b><span>простаивают</span></div>
</div>

<div id="tok">
  <input id="tokInput" type="password" placeholder="токен демона" autocomplete="off">
  <button id="tokSave" style="width:100%;padding:8px;border-radius:8px;border:1px solid var(--line);background:#2b5fd9;color:#fff">Подключиться</button>
</div>
<div id="err"></div>
<main id="ws"></main>
<footer><span id="note">обновление: поток</span><span class="spacer"></span><span id="incidents"></span></footer>

<script>
const TOKEN_KEY = "dsh.token";
const COLORS = { thinking: "#a855f7", running: "#3b82f6", editing: "#f59e0b", done: "#22c55e", idle: "#64748b" };
const LABEL = { thinking: "думает", running: "инструменты", editing: "правит", done: "готово", idle: "простой" };
let stream = null;

function token() { return localStorage.getItem(TOKEN_KEY) || ""; }
function showToken(message) {
  const box = document.getElementById("tok");
  box.style.display = "block";
  box.dataset.message = message || "";
  document.getElementById("err").textContent = message || "";
  document.getElementById("err").style.display = message ? "block" : "none";
}
function saveToken() {
  const value = document.getElementById("tokInput").value.trim();
  if (!value) return;
  localStorage.setItem(TOKEN_KEY, value);
  document.getElementById("tok").style.display = "none";
  document.getElementById("err").style.display = "none";
  connect();
}
function esc(value) {
  return String(value ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
}

function render(data) {
  const counts = data.counts || {};
  const set = (id, value) => { document.getElementById(id).textContent = String(value ?? 0); };
  set("cWorking", counts.working); set("cThinking", counts.thinking); set("cRunning", counts.running);
  set("cEditing", counts.editing); set("cDone", counts.done); set("cIdle", counts.idle);
  document.getElementById("incidents").textContent = data.incidents_open ? "инцидентов: " + data.incidents_open : "";

  const main = document.getElementById("ws");
  const groups = data.workspaces || [];
  if (!groups.length) { main.innerHTML = '<div class="ws"><div class="empty">сессий нет</div></div>'; return; }
  main.innerHTML = groups
    .filter((group) => (group.sessions || []).length > 0 || (group.boards || []).length > 0)
    .map((group) => {
      const sessions = group.sessions || [];
      const rows = sessions.map((s) => {
        const state = s.activity || "idle";
        return `<div class="s ${s.busy ? "working" : ""}">
          <span class="dot" style="background:${COLORS[state]}"></span>
          <span class="name">${esc(s.name || s.id)}</span>
          ${s.role ? `<span class="role">${esc(s.role)}</span>` : ""}
          <span class="state" style="background:${COLORS[state]}">${LABEL[state] || state}</span>
        </div>`;
      }).join("");
      const boards = (group.boards || [])
        .map((board) => `<span class="board">${esc(board.name)} · в работе ${board.in_progress}</span>`)
        .join("");
      return `<section class="ws">
        <div class="wsHead"><b>${esc(group.name)}</b><span>${esc(group.path || "")}</span>
          <span class="count">${sessions.length} сесс.</span></div>
        <div class="rows">${rows || '<div class="empty">нет сессий</div>'}</div>
        ${boards ? `<div class="boards">${boards}</div>` : ""}
      </section>`;
    }).join("");
}

async function pollOnce() {
  const response = await fetch("/v1/overview", { headers: { authorization: "Bearer " + token() } });
  if (response.status === 401) { showToken("токен не принят"); throw new Error("401"); }
  if (!response.ok) throw new Error("HTTP " + response.status);
  render(await response.json());
}

function setLive(on, text) {
  document.getElementById("liveDot").style.background = on ? "#22c55e" : "#ef4444";
  document.getElementById("liveText").textContent = text;
}

async function connect() {
  if (stream) { stream.abort(); stream = null; }
  if (!token()) { showToken(""); return; }
  const controller = new AbortController();
  stream = controller;
  try {
    const response = await fetch("/v1/overview/events", {
      headers: { authorization: "Bearer " + token() },
      signal: controller.signal,
    });
    if (response.status === 401) { showToken("токен не принят"); return; }
    if (!response.ok || !response.body) throw new Error("HTTP " + response.status);
    setLive(true, "поток");
    document.getElementById("note").textContent = "обновление: поток (2 с)";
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
        const dataLine = frame.split("\n").find((line) => line.startsWith("data: "));
        if (!dataLine) continue;
        try { render(JSON.parse(dataLine.slice(6))); } catch (_) {}
      }
    }
    setLive(false, "поток закрыт");
  } catch (error) {
    if (controller.signal.aborted) return;
    setLive(false, "ошибка, опрос");
    document.getElementById("note").textContent = "обновление: опрос (3 с)";
    showToken("Поток недоступен: " + (error.message || error));
    setInterval(() => pollOnce().catch(() => {}), 3000);
  }
}

document.getElementById("tokSave").addEventListener("click", saveToken);
connect();
</script>
</body>
</html>
"##;
