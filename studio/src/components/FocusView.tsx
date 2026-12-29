import type { Session } from '../types'
import { Chat } from './Center'

interface Check {
  text: string
  done: boolean
}

interface DiffLine {
  kind: 'ctx' | 'add' | 'del'
  text: string
}

const CHECKS: Check[] = [
  { text: 'POST /orders принимает UserID и Items', done: true },
  { text: 'Пустой UserID возвращает 400', done: true },
  { text: 'Есть тест на пустой UserID и успешный заказ', done: false },
]

const DIFF: DiffLine[] = [
  { kind: 'ctx', text: '@@ -17,7 +17,14 @@ func (h *OrderHandler) CreateOrder' },
  { kind: 'ctx', text: ' order, err := h.service.Create(r.Context(), req)' },
  { kind: 'ctx', text: ' if err != nil {' },
  { kind: 'add', text: '     http.Error(w, err.Error(), http.StatusInternalServerError)' },
  { kind: 'add', text: '     return' },
  { kind: 'ctx', text: ' }' },
  { kind: 'add', text: ' if req.UserID == "" {' },
  { kind: 'add', text: '     http.Error(w, "UserID is required", http.StatusBadRequest)' },
  { kind: 'add', text: '     return' },
  { kind: 'add', text: ' }' },
  { kind: 'ctx', text: ' json.NewEncoder(w).Encode(order)' },
]

interface Props {
  session: Session | undefined
  onSend: (text: string) => void
}

export function FocusView({ session, onSend }: Props) {
  if (!session) {
    return (
      <div className="focus-view">
        <div className="focus-empty">Сессия исполнителя не найдена. Открой чат в оболочке.</div>
      </div>
    )
  }

  const done = CHECKS.filter((check) => check.done).length

  return (
    <div className="focus-view">
      <header className="focus-head">
        <div>
          <div className="focus-kicker">Фокус задачи</div>
          <h1 className="focus-title">ORD-123 · Реализовать endpoint POST /orders</h1>
          <div className="focus-sub">
            Одна задача, один агент, одно решение. Остальное — в оболочке и в команде справа.
          </div>
        </div>
        <div className="focus-goal">
          <div className="focus-goal-row">
            <span>Цель: Order API</span>
            <span>60%</span>
          </div>
          <div className="progress-bar">
            <div className="fill" style={{ width: '60%' }} />
          </div>
        </div>
      </header>

      <div className="focus-grid">
        <div className="focus-col">
          <section className="focus-panel">
            <div className="focus-panel-head">
              <span>Задача</span>
              <span className="focus-muted">ORD-123</span>
            </div>
            <div className="focus-panel-body">
              <div className="focus-task-title">Реализовать endpoint POST /orders</div>
              <div className="focus-pills">
                <span className="focus-pill status">В работе</span>
                <span className="focus-pill">@Исполнитель</span>
                <span className="focus-pill">task/ORD-123</span>
              </div>
              <p className="focus-desc">
                Добавить POST /orders с валидацией UserID и Items, вернуть 201 и закрыть сценарий тестом.
              </p>
              <div className="focus-checks-title">
                Критерии приёмки · {done} из {CHECKS.length}
              </div>
              <ul className="focus-checklist">
                {CHECKS.map((check) => (
                  <li key={check.text} className={check.done ? 'done' : ''}>
                    <span className="focus-check">{check.done ? '✓' : '○'}</span>
                    <span>{check.text}</span>
                  </li>
                ))}
              </ul>
            </div>
          </section>

          <section className="focus-panel grow focus-chat">
            <Chat session={session} onSend={onSend} />
          </section>
        </div>

        <div className="focus-col">
          <section className="focus-panel grow">
            <div className="focus-panel-head">
              <span>Изменения в коде</span>
              <span className="focus-muted">handler.go</span>
            </div>
            <div className="focus-panel-body diff-body">
              {DIFF.map((line, index) => (
                <div key={index} className={`diff-line ${line.kind}`}>
                  <span className="diff-sign">{line.kind === 'add' ? '+' : line.kind === 'del' ? '-' : ' '}</span>
                  <span className="diff-text">{line.text}</span>
                </div>
              ))}
            </div>
          </section>
        </div>
      </div>
    </div>
  )
}
