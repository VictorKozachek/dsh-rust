import { useEffect, useRef, useState } from 'react'
import './new-studio.css'
import { FILES, SESSIONS, TEAM } from './data/mock'
import type { ChatMessage, FileInfo, SessionsMap } from './types'

type IconName =
  | 'project'
  | 'tasks'
  | 'team'
  | 'design'
  | 'activity'
  | 'settings'
  | 'search'
  | 'folder'
  | 'file'
  | 'kanban'
  | 'session'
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
  folder: <path d="M3 7a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z" />,
  file: (
    <>
      <path d="M6 3h8l4 4v14H6z" />
      <path d="M14 3v4h4" />
    </>
  ),
  kanban: (
    <>
      <rect x="3" y="4" width="5" height="16" rx="1" />
      <rect x="10" y="4" width="5" height="10" rx="1" />
      <rect x="17" y="4" width="4" height="13" rx="1" />
    </>
  ),
  session: <circle cx="12" cy="12" r="6" />,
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

const PROJECT_OPTIONS = ['ОЗОН']
const WORKSPACE_OPTIONS = ['Backend / Service1', 'Backend / Service2', 'Frontend', 'Devops']
const WORKSPACE_NODE_IDS: Record<string, string> = {
  'Backend / Service1': 'service1',
  'Backend / Service2': 'service2',
  Frontend: 'frontend',
  Devops: 'devops',
}

type TreeKind = 'project' | 'folder' | 'file' | 'session' | 'kanban'

interface TreeNode {
  id: string
  label: string
  kind: TreeKind
  path?: string
  sessionId?: string
  badge?: string
  active?: boolean
  children?: TreeNode[]
}

const projectFile = (id: string, label: string, path: string, active = false): TreeNode => ({
  id,
  label,
  kind: 'file',
  path,
  active,
})

const projectSession = (id: string, sessionId: string): TreeNode => ({
  id,
  label: '',
  kind: 'session',
  sessionId,
})

const PROJECT_TREE: TreeNode = {
  id: 'project',
  label: 'ОЗОН',
  kind: 'project',
  children: [
    projectSession('session-analyst', 'analyst'),
    projectSession('session-manager', 'manager'),
    {
      id: 'backend',
      label: 'Backend',
      kind: 'folder',
      children: [
        {
          id: 'service1',
          label: 'Service1',
          kind: 'folder',
          children: [
            { id: 'kanban', label: 'Kanban', kind: 'kanban', badge: '4' },
            {
              id: 'src',
              label: 'src',
              kind: 'folder',
              children: [
                projectFile('file-main', 'main.go', 'backend/service1/src/main.go'),
                projectFile('file-handler', 'handler.go', 'backend/service1/src/handler.go', true),
                projectFile('file-model', 'model.go', 'backend/service1/src/model.go'),
              ],
            },
            projectFile('file-gomod', 'go.mod', 'backend/service1/go.mod'),
            {
              id: 'team',
              label: 'Команда',
              kind: 'folder',
              children: [
                projectSession('team-orchestrator', 'orchestrator'),
                projectSession('team-executor', 'executor'),
                projectSession('team-reviewer', 'reviewer'),
                projectSession('team-tester', 'tester'),
              ],
            },
          ],
        },
        { id: 'service2', label: 'Service2', kind: 'folder' },
      ],
    },
    { id: 'frontend', label: 'Frontend', kind: 'folder' },
    { id: 'devops', label: 'Devops', kind: 'folder', children: [{ id: 'deploy', label: 'Deploy', kind: 'folder' }] },
  ],
}

const FILES_DATA = FILES as unknown as Record<string, FileInfo>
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


function TreeRow({
  node,
  depth,
  openNodes,
  activeSessionId,
  selectedFile,
  activeWorkspaceId,
  onToggle,
  onSelectSession,
  onOpenFile,
}: {
  node: TreeNode
  depth: number
  openNodes: Set<string>
  activeSessionId: string
  selectedFile: string
  activeWorkspaceId: string
  onToggle: (id: string) => void
  onSelectSession: (id: string) => void
  onOpenFile: (path: string) => void
}) {
  const hasChildren = Boolean(node.children?.length)
  const isOpen = openNodes.has(node.id)
  const session = node.sessionId ? SESSIONS_DATA[node.sessionId] : undefined
  const label = node.label || session?.name || 'Сессия'
  const selected =
    (node.kind === 'file' && node.path === selectedFile) ||
    (node.kind === 'session' && node.sessionId === activeSessionId)
  const folderActive = node.kind === 'folder' && node.id === activeWorkspaceId

  const handleClick = () => {
    if (node.kind === 'file' && node.path) onOpenFile(node.path)
    else if (node.kind === 'session' && node.sessionId) onSelectSession(node.sessionId)
    else if (hasChildren) onToggle(node.id)
  }

  return (
    <>
      <div
        className={`v3-tree-row ${node.kind} ${node.active || folderActive ? 'active' : ''} ${selected ? 'selected' : ''}`}
        style={{ paddingLeft: 6 + depth * 13 }}
        onClick={handleClick}
        role="treeitem"
        aria-expanded={hasChildren ? isOpen : undefined}
        title={node.kind === 'kanban' ? 'Канбан: 4 задачи' : label}
      >
        <span className="v3-tree-caret">{hasChildren ? (isOpen ? '▾' : '▸') : ''}</span>
        <span className="v3-tree-icon">
          <Icon
            name={
              node.kind === 'project'
                ? 'project'
                : node.kind === 'folder'
                  ? 'folder'
                  : node.kind === 'file'
                    ? 'file'
                    : node.kind === 'kanban'
                      ? 'kanban'
                      : 'session'
            }
            size={13}
          />
        </span>
        <span className="v3-tree-label">{label}</span>
        {node.badge && <span className="v3-tree-badge">{node.badge}</span>}
        {session && <span className={`v3-status-dot ${session.status}`} />}
      </div>
      {hasChildren && isOpen && node.children?.map((child) => (
        <TreeRow
          key={child.id}
          node={child}
          depth={depth + 1}
          openNodes={openNodes}
          activeSessionId={activeSessionId}
          selectedFile={selectedFile}
          activeWorkspaceId={activeWorkspaceId}
          onToggle={onToggle}
          onSelectSession={onSelectSession}
          onOpenFile={onOpenFile}
        />
      ))}
    </>
  )
}

export default function NewStudioPage() {
  const [activeNav, setActiveNav] = useState('project')
  const [project, setProject] = useState('ОЗОН')
  const [workspace, setWorkspace] = useState('Backend / Service1')
  const [activeSessionId, setActiveSessionId] = useState('executor')
  const [messagesBySession, setMessagesBySession] = useState<Record<string, ChatMessage[]>>(() =>
    Object.fromEntries(
      Object.entries(SESSIONS_DATA).map(([sessionId, session]) => [sessionId, [...session.messages]]),
    ),
  )
  const [text, setText] = useState('')
  const [approval, setApproval] = useState<Approval>('pending')
  const [openNodes, setOpenNodes] = useState<Set<string>>(
    () => new Set(['project', 'backend', 'service1', 'src', 'team']),
  )
  const [selectedFile, setSelectedFile] = useState('backend/service1/src/handler.go')
  const [previewFile, setPreviewFile] = useState<string | null>(null)
  const messagesRef = useRef<HTMLDivElement>(null)
  const activeSession = SESSIONS_DATA[activeSessionId]
  const activeWorkspaceId = WORKSPACE_NODE_IDS[workspace] ?? 'service1'
  const messages = messagesBySession[activeSessionId] ?? []

  useEffect(() => {
    const element = messagesRef.current
    if (element) element.scrollTop = element.scrollHeight
  }, [activeSessionId, messages.length])

  const toggleNode = (nodeId: string) => {
    setOpenNodes((previous) => {
      const next = new Set(previous)
      if (next.has(nodeId)) next.delete(nodeId)
      else next.add(nodeId)
      return next
    })
  }

  const openFile = (path: string) => {
    setSelectedFile(path)
    setPreviewFile(path)
  }

  const send = () => {
    const value = text.trim()
    if (!value) return
    const sessionId = activeSessionId
    const author = SESSIONS_DATA[sessionId]?.name ?? 'Агент'
    setMessagesBySession((previous) => ({
      ...previous,
      [sessionId]: [
        ...(previous[sessionId] ?? []),
        { author: 'Вы', text: value, time: timeNow(), type: 'user' },
      ],
    }))
    setText('')
    window.setTimeout(() => {
      setMessagesBySession((previous) => ({
        ...previous,
        [sessionId]: [
          ...(previous[sessionId] ?? []),
          {
            author,
            text: `Принял: «${value}». Работаю над этим.`,
            time: timeNow(),
            type: 'agent',
          },
        ],
      }))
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
            <select
              className="v3-select"
              aria-label="Проект"
              value={project}
              onChange={(event) => setProject(event.target.value)}
            >
              {PROJECT_OPTIONS.map((option) => <option key={option}>{option}</option>)}
            </select>
            <span className="v3-breadcrumb-sep">/</span>
            <select
              className="v3-select v3-select-workspace"
              aria-label="Воркспейс"
              value={workspace}
              onChange={(event) => setWorkspace(event.target.value)}
            >
              {WORKSPACE_OPTIONS.map((option) => <option key={option}>{option}</option>)}
            </select>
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

            <div className="v3-section-label">ДЕРЕВО ПРОЕКТА</div>
            <div className="v3-tree" role="tree" aria-label="Дерево проекта ОЗОН">
              <TreeRow
                node={PROJECT_TREE}
                depth={0}
                openNodes={openNodes}
                activeSessionId={activeSessionId}
                selectedFile={selectedFile}
                activeWorkspaceId={activeWorkspaceId}
                onToggle={toggleNode}
                onSelectSession={setActiveSessionId}
                onOpenFile={openFile}
              />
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
                <span className="v3-card-meta">@{activeSession?.name ?? 'Агент'}</span>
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

      {previewFile && FILES_DATA[previewFile] && (
        <div className="v3-modal-backdrop" onClick={() => setPreviewFile(null)}>
          <div
            className="v3-modal"
            role="dialog"
            aria-modal="true"
            aria-label={`Файл ${FILES_DATA[previewFile].name}`}
            onClick={(event) => event.stopPropagation()}
          >
            <div className="v3-modal-head">
              <div>
                <div className="v3-kicker">Файл</div>
                <div className="v3-modal-title">{FILES_DATA[previewFile].name}</div>
              </div>
              <button type="button" className="v3-modal-close" onClick={() => setPreviewFile(null)} aria-label="Закрыть">
                ×
              </button>
            </div>
            <div className="v3-modal-path">{previewFile}</div>
            <pre className="v3-modal-code">{FILES_DATA[previewFile].content}</pre>
            <div className="v3-modal-hint">Превью файла из мока; редактор — следующий шаг.</div>
          </div>
        </div>
      )}
    </div>
  )
}
