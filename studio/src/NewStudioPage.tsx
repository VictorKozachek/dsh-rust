import { useEffect, useRef, useState } from 'react'
import './new-studio.css'
import { SESSIONS, TEAM } from './data/mock'
import type { ChatMessage, SessionsMap } from './types'

type IconName = 'project' | 'tasks' | 'team' | 'design' | 'activity' | 'settings' | 'search'
type Approval = 'pending' | 'approved' | 'rejected'

const ICONS: Record<IconName, React.ReactNode> = {
  project: (
    <>
      <rect x="3" y="7" width="18" height="13" rx="2" />
      <path d="M9 7V5a2 2 0 0 1 2-2h2a2 2 0 0 1 2 2v2" />
    </>
  ),
  tasks: (
    <>
      <path d="M9 6h11M9 12h11M9 18h11" />
      <circle cx="4" cy="6" r="1" />
      <circle cx="4" cy="12" r="1" />
      <circle cx="4" cy="18" r="1" />
    </>
  ),
  team: (
    <>
      <circle cx="9" cy="8" r="3" />
      <path d="M3 20a6 6 0 0 1 12 0" />
      <circle cx="17" cy="9" r="2.5" />
      <path d="M16 14.5a5 5 0 0 1 5 5.5" />
    </>
  ),
  design: (
    <>
      <path d="M12 3a9 9 0 1 0 0 18c1.3 0 2-.8 2-1.8 0-.9-.6-1.4-.6-2.2 0-1 .8-1.8 2-1.8H17a4 4 0 0 0 4-4c0-4.5-4-8.2-9-8.2Z" />
      <circle cx="7.5" cy="11.5" r="1" />
      <circle cx="10" cy="7.5" r="1" />
      <circle cx="14.5" cy="8" r="1" />
    </>
  ),
  activity: <path d="M3 12h4l2.5-7 5 14L17 12h4" />,
  settings: (
    <>
      <path d="M4 6h16M4 12h16M4 18h16" />
      <circle cx="9" cy="6" r="2" />
      <circle cx="15" cy="12" r="2" />
      <circle cx="8" cy="18" r="2" />
    </>
  ),
  search: (
    <>
      <circle cx="11" cy="11" r="6" />
      <path d="m16 16 4 4" />
    </>
  ),
}

function Icon({ name, size = 20 }: { name: IconName; size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.6"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {ICONS[name]}
    </svg>
  )
}

const NAV: { id: string; label: string; icon: IconName }[] = [
  { id: 'project', label: 'Проект', icon: 'project' },
  { id: 'tasks', label: 'Задачи', icon: 'tasks' },
  { id: 'team', label: 'Команда', icon: 'team' },
  { id: 'design', label: 'Дизайн', icon: 'design' },
  { id: 'activity', label: 'Лента', icon: 'activity' },
  { id: 'settings', label: 'Настройки', icon: 'settings' },
]

const WORKSPACES = [
  { name: 'Backend / Service1', active: true },
  { name: 'Backend / Service2', active: false },
  { name: 'Frontend', active: false },
  { name: 'Devops', active: false },
]

const SESSION_ORDER = ['analyst', 'orchestrator', 'executor', 'reviewer', 'tester']
const STATUS_LABEL: Record<string, string> = {
  running: 'работает',
  active: 'в работе',
  idle: 'свободен',
  stopped: 'остановлен',
}

const CHECKLIST = [
  { text: 'POST /orders принимает UserID и Items', done: true },
  { text: 'Пустой UserID возвращает 400', done: true },
  { text: 'Есть тест на пустой UserID и успешный заказ', done: false },
]

const DIFF_LINES = [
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

const SESSIONS_DATA = SESSIONS as unknown as SessionsMap
const TEAM_DATA = TEAM as unknown as { role: string; session: string; status: string }[]

function timeNow(): string {
  const now = new Date()
  return `${String(now.getHours()).padStart(2, '0')}:${String(now.getMinutes()).padStart(2, '0')}`
}

function GoalRing({ value }: { value: number }) {
  const radius = 26
  const circumference = 2 * Math.PI * radius
  return (
    <svg className="v3-ring" width="68" height="68" viewBox="0 0 68 68" aria-label={`Цель выполнена на ${value}%`}>
      <circle cx="34" cy="34" r={radius} className="v3-ring-track" />
      <circle
        cx="34"
        cy="34"
        r={radius}
        className="v3-ring-value"
        strokeDasharray={`${(circumference * value) / 100} ${circumference}`}
      />
      <text x="34" y="38" textAnchor="middle" className="v3-ring-text">{value}%</text>
    </svg>
  )
}

export default function NewStudioPage() {
  const [activeNav, setActiveNav] = useState('project')
  const [messages, setMessages] = useState<ChatMessage[]>(() => [...SESSIONS_DATA.executor.messages])
  const [text, setText] = useState('')
  const [approval, setApproval] = useState<Approval>('pending')
  const messagesRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    const element = messagesRef.current
    if (element) element.scrollTop = element.scrollHeight
  }, [messages.length])

  const send = () => {
    const value = text.trim()
    if (!value) return
    setMessages((previous) => [...previous, { author: 'Вы', text: value, time: timeNow(), type: 'user' }])
    setText('')
    window.setTimeout(() => {
      setMessages((previous) => [
        ...previous,
        {
          author: 'Исполнитель',
          text: `Принял: «${value}». Работаю над этим.`,
          time: timeNow(),
          type: 'agent',
        },
      ])
    }, 700)
  }

  const done = CHECKLIST.filter((item) => item.done).length

  return (
    <div className="v3-page">
      <div className="v3-app">
        <header className="v3-topbar">
          <div className="v3-brand">
            <div className="v3-logo">DS</div>
            <div>
              <div className="v3-brand-name">DS Studio</div>
              <div className="v3-brand-sub">AI-native workspace</div>
            </div>
          </div>
          <div className="v3-breadcrumb">
            <span>ОЗОН</span>
            <span className="v3-breadcrumb-sep">/</span>
            <span className="v3-breadcrumb-muted">Backend · Service1</span>
          </div>
          <label className="v3-search">
            <Icon name="search" size={16} />
            <input aria-label="Поиск" placeholder="Поиск по проекту, задачам и агентам..." />
          </label>
          <div className="v3-top-right">
            <div className="v3-top-goal">
              <span>Цель</span>
              <strong>60%</strong>
            </div>
            <div className="v3-avatar v3-avatar-user">В</div>
            <a className="v3-legacy-link" href="/?legacy=1">Оболочка</a>
          </div>
        </header>

        <div className="v3-body">
          <nav className="v3-rail" aria-label="Разделы">
            {NAV.map((item) => (
              <button
                key={item.id}
                type="button"
                className={`v3-nav-item ${activeNav === item.id ? 'active' : ''}`}
                onClick={() => setActiveNav(item.id)}
                aria-pressed={activeNav === item.id}
              >
                <span className="v3-nav-icon"><Icon name={item.icon} size={19} /></span>
                <span>{item.label}</span>
              </button>
            ))}
          </nav>

          <aside className="v3-projects">
            <div className="v3-kicker">Проект</div>
            <div className="v3-project-title">ОЗОН</div>
            <div className="v3-panel-sub">Рабочее пространство</div>

            <div className="v3-section-label">ПРОСТРАНСТВО</div>
            <div className="v3-workspace-list">
              {WORKSPACES.map((workspace) => (
                <div key={workspace.name} className={`v3-workspace ${workspace.active ? 'active' : ''}`}>
                  <span className="v3-workspace-dot" />
                  <span>{workspace.name}</span>
                </div>
              ))}
            </div>

            <div className="v3-section-label">СЕССИИ</div>
            <div className="v3-session-list">
              {SESSION_ORDER.map((sessionId) => {
                const session = SESSIONS_DATA[sessionId]
                if (!session) return null
                return (
                  <div key={sessionId} className="v3-session">
                    <span className={`v3-status-dot ${session.status}`} />
                    <span>{session.name}</span>
                  </div>
                )
              })}
            </div>

            <div className="v3-project-foot">
              <div className="v3-foot-label">Правила и скиллы</div>
              <div className="v3-foot-value">команда · 5 файлов</div>
            </div>
          </aside>

          <main className="v3-main">
            <div className="v3-main-head">
              <div>
                <div className="v3-kicker">Фокус задачи</div>
                <h1 className="v3-title">ORD-123 · Реализовать endpoint POST /orders</h1>
                <div className="v3-subtitle">
                  Одна задача, один агент, одно решение. Критерии: {done} из {CHECKLIST.length}.
                </div>
              </div>
              <div className="v3-head-meta">
                <span className="v3-pill v3-pill-active">В работе</span>
                <span className="v3-pill">task/ORD-123</span>
              </div>
            </div>

            <section className="v3-card v3-chat-card">
              <div className="v3-card-head">
                <span>Диалог с агентом</span>
                <span className="v3-card-meta">@Исполнитель</span>
              </div>
              <div className="v3-messages" ref={messagesRef}>
                {messages.map((message, index) => (
                  <div key={index} className={`v3-message ${message.type}`}>
                    <div className="v3-message-author">
                      {message.author}
                      <span>{message.time}</span>
                    </div>
                    <div className="v3-message-text">{message.text}</div>
                  </div>
                ))}
              </div>
              <div className="v3-composer">
                <input
                  value={text}
                  onChange={(event) => setText(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === 'Enter') send()
                  }}
                  placeholder="Написать агенту..."
                  aria-label="Сообщение агенту"
                />
                <button type="button" onClick={send}>Отправить</button>
              </div>
            </section>

            <section className="v3-card v3-diff-card">
              <div className="v3-card-head">
                <span>Изменения в коде</span>
                <span className="v3-card-meta">handler.go</span>
              </div>
              <div className="v3-diff">
                {DIFF_LINES.map((line, index) => (
                  <div key={index} className={`v3-diff-line ${line.kind}`}>
                    <span>{line.kind === 'add' ? '+' : line.kind === 'del' ? '-' : ' '}</span>
                    <code>{line.text}</code>
                  </div>
                ))}
              </div>
            </section>

            <div className="v3-checks">
              {CHECKLIST.map((item) => (
                <div key={item.text} className={`v3-check ${item.done ? 'done' : ''}`}>
                  <span>{item.done ? '✓' : '○'}</span>
                  {item.text}
                </div>
              ))}
            </div>
          </main>

          <aside className="v3-team">
            <div className="v3-goal-card">
              <GoalRing value={60} />
              <div>
                <div className="v3-kicker">Цель</div>
                <div className="v3-goal-name">Order API</div>
                <div className="v3-panel-sub">60% · 3 активных задачи</div>
              </div>
            </div>

            <div className="v3-team-label">КОМАНДА</div>
            <div className="v3-agent-list">
              {TEAM_DATA.map((member) => (
                <div className="v3-agent" key={member.role}>
                  <div className={`v3-avatar v3-avatar-${member.session}`}>{member.role.slice(0, 1)}</div>
                  <div className="v3-agent-copy">
                    <div className="v3-agent-name">{member.role}</div>
                    <div className="v3-agent-status">
                      <span className={`v3-status-dot ${member.status}`} />
                      {STATUS_LABEL[member.status] ?? member.status}
                    </div>
                  </div>
                  <span className="v3-agent-chevron">›</span>
                </div>
              ))}
            </div>

            <div className="v3-approval-card">
              <div className="v3-approval-eyebrow">
                <span className="v3-approval-bullet" />
                Нужно ваше решение
              </div>
              <div className="v3-approval-title">Слияние task/ORD-123 в main</div>
              <div className="v3-approval-copy">
                Агент подготовил изменения. Merge и push выполняет только человек.
              </div>
              {approval === 'pending' ? (
                <div className="v3-approval-actions">
                  <button type="button" className="v3-approve" onClick={() => setApproval('approved')}>
                    Одобрить
                  </button>
                  <button type="button" className="v3-reject" onClick={() => setApproval('rejected')}>
                    Отклонить
                  </button>
                </div>
              ) : (
                <div className={`v3-approval-result ${approval}`}>
                  {approval === 'approved' ? 'Одобрено (демо)' : 'Отклонено (демо)'}
                </div>
              )}
              <div className="v3-approval-hint">Прототип: действие не отправляется на сервер.</div>
            </div>
          </aside>
        </div>
      </div>
    </div>
  )
}
