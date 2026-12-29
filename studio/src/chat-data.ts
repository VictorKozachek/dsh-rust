import { SESSIONS } from './data/mock'
import type { SessionsMap } from './types'

export type ChatAttachment = {
  name: string
  size?: string
}

export type ChatBlock =
  | { kind: 'reasoning'; text: string; running?: boolean }
  | {
      kind: 'command'
      name: string
      summary?: string
      output?: string
      status: 'running' | 'ok' | 'error'
      durationMs?: number
    }
  | { kind: 'text'; text: string }
  | { kind: 'notice'; text: string }

export type RichMessage = {
  id: string
  role: 'user' | 'assistant'
  author: string
  time: string
  blocks: ChatBlock[]
  attachments?: ChatAttachment[]
  tokens?: number
  ms?: number
  running?: boolean
}

const SESSIONS_DATA = SESSIONS as unknown as SessionsMap

const simpleThread = (sessionId: string): RichMessage[] =>
  (SESSIONS_DATA[sessionId]?.messages ?? []).map((message, index) => ({
    id: `${sessionId}-base-${index}`,
    role: message.type === 'user' ? 'user' : 'assistant',
    author: message.author,
    time: message.time,
    blocks: [{ kind: 'text', text: message.text }],
  }))

const RICH_EXECUTOR: RichMessage[] = [
  {
    id: 'executor-1',
    role: 'user',
    author: 'Вы',
    time: '10:05',
    blocks: [{ kind: 'text', text: 'Реализуй ORD-123: POST /orders с валидацией UserID и Items.' }],
    attachments: [{ name: 'handler.go', size: '0.7 КБ' }],
  },
  {
    id: 'executor-2',
    role: 'assistant',
    author: 'Исполнитель',
    time: '10:06',
    blocks: [
      {
        kind: 'reasoning',
        text: 'Сначала посмотрю текущий handler и модель заказа, чтобы не ломать существующий контракт. В запросе уже есть UserID и Items; проверю, где именно создаётся заказ.\n\nПлан: прочитать handler.go, добавить валидацию до вызова сервиса, затем прогнать го-тесты и проверить граничный случай с пустым UserID.',
      },
      {
        kind: 'command',
        name: 'read_file',
        summary: 'handler.go · 21 строка',
        output: 'package main\n\nfunc (h *OrderHandler) CreateOrder(w http.ResponseWriter, r *http.Request) {\n    var req CreateOrderRequest\n    if err := json.NewDecoder(r.Body).Decode(&req); err != nil {\n        http.Error(w, err.Error(), http.StatusBadRequest)\n        return\n    }\n    order, err := h.service.Create(r.Context(), req)\n    // TODO: добавить валидацию\n    json.NewEncoder(w).Encode(order)\n}',
        status: 'ok',
        durationMs: 820,
      },
      {
        kind: 'command',
        name: 'apply_patch',
        summary: 'handler.go · проверка пустого UserID',
        output: '@@ -17,7 +17,14 @@ func (h *OrderHandler) CreateOrder\n+    if req.UserID == "" {\n+        http.Error(w, "UserID is required", http.StatusBadRequest)\n+        return\n+    }',
        status: 'ok',
        durationMs: 340,
      },
      {
        kind: 'command',
        name: 'bash',
        summary: 'go test ./...',
        output: 'ok  \tgithub.com/ozon/service1/src\t2.14s\nPASS',
        status: 'ok',
        durationMs: 2140,
      },
      {
        kind: 'text',
        text: 'Готово. Что сделано:\n\n- добавлен `POST /orders` с валидацией `UserID` и `Items`;\n- пустой `UserID` возвращает `400`;\n- тесты проходят: **14 passed**.\n\nВетка: `task/ORD-123`, готово к ревью.',
      },
    ],
    tokens: 1840,
    ms: 12400,
  },
  {
    id: 'executor-3',
    role: 'user',
    author: 'Вы',
    time: '10:22',
    blocks: [{ kind: 'text', text: 'Добавь тест на пустой UserID и покажи diff.' }],
  },
  {
    id: 'executor-4',
    role: 'assistant',
    author: 'Исполнитель',
    time: '10:23',
    blocks: [
      {
        kind: 'reasoning',
        text: 'Нужен отдельный тест на граничный случай. Проверю, как устроены существующие тесты, и добавлю кейс с пустым UserID. Затем прогоню только этот пакет.',
      },
      {
        kind: 'command',
        name: 'read_file',
        summary: 'handler_test.go',
        output: '--- a/handler_test.go\n+++ b/handler_test.go\n@@\n+func TestCreateOrderRejectsEmptyUserID(t *testing.T) { ... }',
        status: 'ok',
        durationMs: 510,
      },
      {
        kind: 'command',
        name: 'bash',
        summary: 'go test ./... -run TestCreateOrder',
        output: 'ok  \tgithub.com/ozon/service1/src\t0.42s\nPASS',
        status: 'ok',
        durationMs: 640,
      },
      {
        kind: 'text',
        text: 'Тест добавлен, пакет зелёный. Diff — в карточке задачи; можно передавать ревьюеру.',
      },
    ],
    tokens: 980,
    ms: 6400,
  },
]

const RICH_REVIEWER: RichMessage[] = [
  {
    id: 'reviewer-1',
    role: 'user',
    author: 'Вы',
    time: '10:15',
    blocks: [{ kind: 'text', text: 'Проверь ORD-124: валидация запроса.' }],
  },
  {
    id: 'reviewer-2',
    role: 'assistant',
    author: 'Ревьювер',
    time: '10:18',
    blocks: [
      {
        kind: 'reasoning',
        text: 'Смотрю diff и критерии приёмки. Особое внимание — пустые поля, коды ответа и покрытие тестами. Если не хватает теста, верну с замечанием.',
      },
      {
        kind: 'command',
        name: 'git diff',
        summary: 'task/ORD-124 · 2 файла',
        output: '+ if req.UserID == "" {\n+     http.Error(w, "UserID is required", http.StatusBadRequest)\n+     return\n+ }',
        status: 'ok',
        durationMs: 390,
      },
      {
        kind: 'command',
        name: 'bash',
        summary: 'go test ./...',
        output: 'ok  \tgithub.com/ozon/service1/src\t2.01s\nPASS',
        status: 'ok',
        durationMs: 2010,
      },
      {
        kind: 'text',
        text: 'Проверил: **замечаний нет**. Валидация на месте, пустой `UserID` даёт `400`, тесты зелёные.\n\nМожно переводить в тестирование.',
      },
    ],
    tokens: 760,
    ms: 4800,
  },
]

export const INITIAL_THREADS: Record<string, RichMessage[]> = {
  ...Object.fromEntries(Object.keys(SESSIONS_DATA).map((id) => [id, simpleThread(id)])),
  executor: RICH_EXECUTOR,
  reviewer: RICH_REVIEWER,
}
