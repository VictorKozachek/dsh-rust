import { useEffect, useRef, useState } from 'react'
import './new-studio.css'
import { RichChat } from './RichChat'
import { TestTreeView, countTestResults } from './TestTreeView'
import type { TestNode } from './components/TestTree'
import { INITIAL_THREADS, type ChatAttachment, type ChatBlock, type RichMessage } from './chat-data'
import {
  DB_CONNECTIONS,
  FILES,
  GIT_STATUS,
  GOALS,
  KANBAN_COLUMNS,
  PLUGINS,
  SERVICES,
  SESSIONS,
  TEAM,
  TEST_TREE,
  TRACKER_ISSUES,
} from './data/mock'
import type { ChatMessage, FileInfo, Goal, KanbanColumn, Service, SessionsMap } from './types'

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
  | 'focus'
  | 'tools'
  | 'tests'
type Approval = 'pending' | 'approved' | 'rejected'
type ScreenKind = 'focus' | 'editor' | 'chat' | 'kanban' | 'team' | 'tests' | 'rules' | 'design' | 'tools' | 'activity' | 'settings'
type AppTab = { id: string; kind: ScreenKind; title: string; file?: string; sessionId?: string }
type ModalKind = 'rule' | 'skill' | 'goal' | 'task' | 'palette'
type KnowledgeItem = { id: string; name: string; description: string; content: string; path?: string }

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
  focus: (
    <>
      <circle cx="12" cy="12" r="7" />
      <circle cx="12" cy="12" r="1.8" />
      <path d="M12 2v3M12 19v3M2 12h3M19 12h3" />
    </>
  ),
  tools: <path d="M14 6a4 4 0 0 0-5 5L4 16v4h4l5-5a4 4 0 0 0 5-5l-2 2-2-2 2-2Z" />,
  tests: (
    <>
      <path d="M9 3h6M10 3v6l-4.5 8.5A2 2 0 0 0 7.3 21h9.4a2 2 0 0 0 1.8-3.5L14 9V3" />
      <path d="M8.5 15h7" />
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

const NAV: { id: ScreenKind; label: string; icon: IconName }[] = [
  { id: 'focus', label: 'Фокус', icon: 'focus' },
  { id: 'editor', label: 'Код', icon: 'file' },
  { id: 'kanban', label: 'Задачи', icon: 'tasks' },
  { id: 'team', label: 'Команда', icon: 'team' },
  { id: 'tests', label: 'Тесты', icon: 'tests' },
  { id: 'rules', label: 'Правила', icon: 'file' },
  { id: 'design', label: 'Дизайн', icon: 'design' },
  { id: 'tools', label: 'Инструменты', icon: 'tools' },
  { id: 'activity', label: 'Лента', icon: 'activity' },
  { id: 'settings', label: 'Настройки', icon: 'settings' },
]

const SCREEN_TITLES: Record<ScreenKind, string> = {
  focus: 'Фокус',
  editor: 'Файл',
  chat: 'Чат',
  kanban: 'Задачи',
  team: 'Команда и цели',
  tests: 'Тесты',
  rules: 'Правила и скиллы',
  design: 'Дизайн',
  tools: 'Инструменты',
  activity: 'Лента',
  settings: 'Настройки',
}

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
            {
              id: 'knowledge',
              label: 'Правила и скиллы',
              kind: 'folder',
              children: [
                projectFile('rule-code-style', 'code-style.md', 'backend/service1/team/rules/code-style.md'),
                projectFile('rule-review', 'review-checklist.md', 'backend/service1/team/rules/review-checklist.md'),
                projectFile('skill-test-gen', 'test-generation.md', 'backend/service1/team/skills/test-generation.md'),
                projectFile('skill-scaffold', 'endpoint-scaffold.md', 'backend/service1/team/skills/endpoint-scaffold.md'),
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

const SESSION_ORDER: string[] = ['analyst', 'orchestrator', 'executor', 'reviewer', 'tester']

const RULE_PATHS = [
  'backend/service1/team/rules/code-style.md',
  'backend/service1/team/rules/review-checklist.md',
]
const SKILL_PATHS = [
  'backend/service1/team/skills/test-generation.md',
  'backend/service1/team/skills/endpoint-scaffold.md',
]

const knowledgeFromPaths = (paths: string[]): KnowledgeItem[] => {
  const items: KnowledgeItem[] = []
  for (const path of paths) {
    const file = FILES_DATA[path]
    if (!file) continue
    items.push({
      id: path,
      name: file.name,
      description: file.content.split('\n').find((line) => line.trim())?.replace(/^#\s*/, '') ?? '',
      content: file.content,
      path,
    })
  }
  return items
}

const GOALS_DATA = GOALS as unknown as Goal[]
const COLUMNS_DATA = KANBAN_COLUMNS as unknown as KanbanColumn[]
const SERVICES_DATA = SERVICES as unknown as Service[]
const GIT_DATA = GIT_STATUS as unknown as { branch: string; ahead: number; behind: number; files: { status: string; path: string }[] }
const ISSUES_DATA = TRACKER_ISSUES as unknown as { key: string; title: string; status: string; assignee: string; priority: string }[]
const DB_DATA = DB_CONNECTIONS as unknown as { name: string; access: string; status: string }[]
const PLUGIN_DATA = PLUGINS as unknown as { name: string; status: string }[]
const TEST_DATA = TEST_TREE as unknown as TestNode[]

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
  onOpenScreen,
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
  onOpenScreen: (kind: ScreenKind) => void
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
    else if (node.kind === 'kanban') onOpenScreen('kanban')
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
          onOpenScreen={onOpenScreen}
        />
      ))}
    </>
  )
}

export default function NewStudioPage() {
  const [activeNav, setActiveNav] = useState<ScreenKind>('editor')
  const [project, setProject] = useState('ОЗОН')
  const [workspace, setWorkspace] = useState('Backend / Service1')
  const [activeSessionId, setActiveSessionId] = useState('executor')
  const [messagesBySession, setMessagesBySession] = useState<Record<string, ChatMessage[]>>(() =>
    Object.fromEntries(
      Object.entries(SESSIONS_DATA).map(([sessionId, session]) => [sessionId, [...session.messages]]),
    ),
  )
  const [threads, setThreads] = useState<Record<string, RichMessage[]>>(() =>
    Object.fromEntries(Object.entries(INITIAL_THREADS).map(([sessionId, messages]) => [sessionId, [...messages]])),
  )
  const [busySessions, setBusySessions] = useState<Record<string, boolean>>({})
  const timersRef = useRef<Record<string, number[]>>({})
  const [text, setText] = useState('')
  const [approval, setApproval] = useState<Approval>('pending')
  const [openNodes, setOpenNodes] = useState<Set<string>>(
    () => new Set(['project', 'backend', 'service1', 'src', 'team', 'knowledge']),
  )
  const [selectedFile, setSelectedFile] = useState('backend/service1/src/handler.go')
  const [previewFile, setPreviewFile] = useState<string | null>(null)
  const [fileContents, setFileContents] = useState<Record<string, string>>(() =>
    Object.fromEntries(Object.entries(FILES_DATA).map(([path, file]) => [path, file.content])),
  )
  const [dirtyFiles, setDirtyFiles] = useState<Record<string, boolean>>({})
  const initialFile = 'backend/service1/src/handler.go'
  const [tabs, setTabs] = useState<AppTab[]>([
    { id: 'focus', kind: 'focus', title: 'Фокус' },
    { id: `file:${initialFile}`, kind: 'editor', title: 'handler.go', file: initialFile },
  ])
  const [activeTabId, setActiveTabId] = useState(`file:${initialFile}`)
  const [goals, setGoals] = useState<Goal[]>(() => [...GOALS_DATA])
  const [rules, setRules] = useState<KnowledgeItem[]>(() => knowledgeFromPaths(RULE_PATHS))
  const [skills, setSkills] = useState<KnowledgeItem[]>(() => knowledgeFromPaths(SKILL_PATHS))
  const [kanban, setKanban] = useState<KanbanColumn[]>(() => COLUMNS_DATA.map((column) => ({ ...column, cards: [...column.cards] })))
  const [services, setServices] = useState<Service[]>(() => SERVICES_DATA.map((service) => ({ ...service })))
  const [modal, setModal] = useState<ModalKind | null>(null)
  const [form, setForm] = useState({ title: '', description: '', content: '', column: 'backlog' })
  const [knowledgeTab, setKnowledgeTab] = useState<'rules' | 'skills'>('rules')
  const [toolTab, setToolTab] = useState<'git' | 'tracker' | 'db' | 'plugins' | 'services' | 'tests'>('git')
  const messagesRef = useRef<HTMLDivElement>(null)
  const activeSession = SESSIONS_DATA[activeSessionId]
  const activeWorkspaceId = WORKSPACE_NODE_IDS[workspace] ?? 'service1'
  const messages = messagesBySession[activeSessionId] ?? []
  const activeTab = tabs.find((tab) => tab.id === activeTabId) ?? tabs[0]
  const activeKind = activeTab?.kind ?? 'focus'

  useEffect(() => {
    const element = messagesRef.current
    if (element) element.scrollTop = element.scrollHeight
  }, [activeSessionId, messages.length, activeTabId])

  const toggleNode = (nodeId: string) => {
    setOpenNodes((previous) => {
      const next = new Set(previous)
      if (next.has(nodeId)) next.delete(nodeId)
      else next.add(nodeId)
      return next
    })
  }

  const openTab = (tab: AppTab) => {
    setTabs((previous) => (previous.some((item) => item.id === tab.id) ? previous : [...previous, tab]))
    setActiveTabId(tab.id)
    if (tab.file) setSelectedFile(tab.file)
    if (tab.sessionId) setActiveSessionId(tab.sessionId)
  }

  const openFile = (path: string) => {
    setActiveNav('editor')
    openTab({
      id: `file:${path}`,
      kind: 'editor',
      title: FILES_DATA[path]?.name ?? path.split('/').pop() ?? path,
      file: path,
    })
  }

  const openChat = (sessionId: string) => {
    openTab({
      id: `chat:${sessionId}`,
      kind: 'chat',
      title: `@${SESSIONS_DATA[sessionId]?.name ?? sessionId}`,
      sessionId,
    })
  }

  const openScreen = (kind: ScreenKind) => {
    if (kind === 'chat') return
    if (kind === 'editor') {
      setActiveNav('editor')
      openFile(selectedFile)
      return
    }
    if (kind === 'focus') setActiveSessionId('executor')
    openTab({
      id: kind === 'focus' ? 'focus' : `screen:${kind}`,
      kind,
      title: SCREEN_TITLES[kind],
    })
    setActiveNav(kind)
  }

  const selectTab = (tabId: string) => {
    const tab = tabs.find((item) => item.id === tabId)
    setActiveTabId(tabId)
    if (tab?.file) setSelectedFile(tab.file)
    if (tab?.sessionId) setActiveSessionId(tab.sessionId)
    if (tab?.kind === 'focus') setActiveSessionId('executor')
    if (tab?.kind === 'editor') setActiveNav('editor')
    else if (tab && tab.kind !== 'chat') setActiveNav(tab.kind)
  }

  const closeTab = (tabId: string) => {
    const remaining = tabs.filter((tab) => tab.id !== tabId)
    if (remaining.length === 0) {
      setTabs([{ id: 'focus', kind: 'focus', title: 'Фокус' }])
      setActiveTabId('focus')
      setActiveNav('focus')
      return
    }
    setTabs(remaining)
    if (activeTabId === tabId) {
      const next = remaining[remaining.length - 1]
      setActiveTabId(next.id)
      if (next.file) setSelectedFile(next.file)
      if (next.sessionId) setActiveSessionId(next.sessionId)
      if (next.kind !== 'editor' && next.kind !== 'chat') setActiveNav(next.kind)
    }
  }

  const openCreate = (kind: ModalKind) => {
    setForm({ title: '', description: '', content: '', column: 'backlog' })
    setModal(kind)
  }

  const closeModal = () => {
    setModal(null)
    setForm({ title: '', description: '', content: '', column: 'backlog' })
  }

  const saveFile = (path: string) => {
    setDirtyFiles((previous) => ({ ...previous, [path]: false }))
  }

  const submitForm = () => {
    const title = form.title.trim()
    if (modal === 'rule' && title) {
      setRules((previous) => [
        ...previous,
        { id: `rule-${Date.now()}`, name: title, description: form.description, content: form.content || `# ${title}` },
      ])
      closeModal()
    } else if (modal === 'skill' && title) {
      setSkills((previous) => [
        ...previous,
        { id: `skill-${Date.now()}`, name: title, description: form.description, content: form.content || `# ${title}` },
      ])
      closeModal()
    } else if (modal === 'goal' && title) {
      setGoals((previous) => [
        ...previous,
        {
          id: `G-${String(previous.length + 1).padStart(3, '0')}`,
          name: title,
          progress: 0,
          status: 'active',
          meta: form.description || 'новая цель',
        },
      ])
      closeModal()
    } else if (modal === 'task' && title) {
      setKanban((previous) =>
        previous.map((column) =>
          column.key === form.column
            ? {
                ...column,
                cards: [
                  ...column.cards,
                  { id: `#K-${String(Date.now()).slice(-3)}`, title, lead: null, action: null },
                ],
              }
            : column,
        ),
      )
      closeModal()
    }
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

  const sendRich = (sessionId: string, value: string, attachments: ChatAttachment[]) => {
    if (busySessions[sessionId]) return
    const name = SESSIONS_DATA[sessionId]?.name ?? 'Агент'
    const time = timeNow()
    const userId = `user-${Date.now()}`
    const assistantId = `assistant-${Date.now() + 1}`
    const userMessage: RichMessage = {
      id: userId,
      role: 'user',
      author: 'Вы',
      time,
      blocks: [{ kind: 'text', text: value }],
      attachments,
    }
    const assistantMessage: RichMessage = {
      id: assistantId,
      role: 'assistant',
      author: name,
      time,
      running: true,
      blocks: [
        {
          kind: 'reasoning',
          running: true,
          text: `Разбираю запрос: «${value}». Смотрю контекст проекта, связанные файлы и план действий. Сначала прочитаю нужный код, затем выполню проверки и вернусь с результатом.`,
        },
      ],
    }
    setThreads((previous) => ({ ...previous, [sessionId]: [...(previous[sessionId] ?? []), userMessage, assistantMessage] }))
    setBusySessions((previous) => ({ ...previous, [sessionId]: true }))
    timersRef.current[sessionId] = []
    const schedule = (delay: number, action: () => void) => {
      const timer = window.setTimeout(action, delay)
      timersRef.current[sessionId] = [...(timersRef.current[sessionId] ?? []), timer]
    }
    const patch = (updater: (message: RichMessage) => RichMessage) => {
      setThreads((previous) => ({
        ...previous,
        [sessionId]: (previous[sessionId] ?? []).map((message) => message.id === assistantId ? updater(message) : message),
      }))
    }
    const updateBlocks = (updater: (blocks: ChatBlock[]) => ChatBlock[]) => {
      patch((message) => ({ ...message, blocks: updater(message.blocks) }))
    }
    schedule(650, () => {
      updateBlocks((blocks) => [
        ...blocks.map((block) => block.kind === 'reasoning' ? { ...block, running: false } : block),
        {
          kind: 'command',
          name: 'read_file',
          summary: 'handler.go',
          output: 'package main\n\nfunc (h *OrderHandler) CreateOrder(w http.ResponseWriter, r *http.Request) { ... }',
          status: 'running',
        },
      ])
    })
    schedule(1350, () => {
      updateBlocks((blocks) => [
        ...blocks.map((block): ChatBlock => block.kind === 'command' && block.status === 'running' ? { ...block, status: 'ok', durationMs: 420 } : block),
        { kind: 'command', name: 'bash', summary: 'go test ./...', output: 'ok  github.com/ozon/service1/src  0.42s\nPASS', status: 'running' },
      ])
    })
    schedule(2250, () => {
      patch((message) => ({
        ...message,
        running: false,
        tokens: 1240,
        ms: 3200,
        blocks: [
          ...message.blocks.map((block): ChatBlock => {
            if (block.kind === 'command' && block.status === 'running') return { ...block, status: 'ok', durationMs: 640 }
            if (block.kind === 'reasoning') return { ...block, running: false }
            return block
          }),
          {
            kind: 'text',
            text: `Готово по запросу: «${value}».\n\n- посмотрел контекст и связанные файлы;\n- выполнил команды и проверил результат;\n- готово к следующему шагу.\n\n${attachments.length > 0 ? `Вложения: ${attachments.map((file) => file.name).join(', ')}.` : ''}`,
          },
        ],
      }))
      setBusySessions((previous) => ({ ...previous, [sessionId]: false }))
    })
  }

  const stopRich = (sessionId: string) => {
    for (const timer of timersRef.current[sessionId] ?? []) window.clearTimeout(timer)
    timersRef.current[sessionId] = []
    setThreads((previous) => ({
      ...previous,
      [sessionId]: (previous[sessionId] ?? []).map((message) => {
        if (!message.running) return message
        return {
          ...message,
          running: false,
          blocks: [
            ...message.blocks.map((block): ChatBlock => {
              if (block.kind === 'reasoning') return { ...block, running: false }
              if (block.kind === 'command' && block.status === 'running') return { ...block, status: 'error', summary: 'остановлено' }
              return block
            }),
            { kind: 'notice', text: 'Остановлено пользователем.' },
          ],
        }
      }),
    }))
    setBusySessions((previous) => ({ ...previous, [sessionId]: false }))
  }

  const done = CHECKLIST.filter((item) => item.done).length

  const tabIcons: Record<ScreenKind, IconName> = {
    focus: 'focus',
    editor: 'file',
    chat: 'session',
    kanban: 'kanban',
    team: 'team',
    tests: 'tests',
    rules: 'file',
    design: 'design',
    tools: 'tools',
    activity: 'activity',
    settings: 'settings',
  }

  const renderTabs = () => (
    <div className="v3-tabbar" role="tablist" aria-label="Открытые экраны">
      {tabs.map((tab) => (
        <div
          key={tab.id}
          role="tab"
          aria-selected={tab.id === activeTabId}
          className={`v3-tab ${tab.id === activeTabId ? 'active' : ''}`}
          onClick={() => selectTab(tab.id)}
        >
          <Icon name={tabIcons[tab.kind]} size={13} />
          <span>{tab.title}</span>
          <button
            type="button"
            className="v3-tab-close"
            aria-label={`Закрыть ${tab.title}`}
            onClick={(event) => {
              event.stopPropagation()
              closeTab(tab.id)
            }}
          >
            ×
          </button>
        </div>
      ))}
      <button type="button" className="v3-tab-add" title="Открыть экран" onClick={() => openCreate('palette')}>
        ＋
      </button>
    </div>
  )

  const renderEditor = () => {
    const path = activeTab?.file ?? selectedFile
    const file = FILES_DATA[path]
    const content = fileContents[path] ?? file?.content ?? ''
    const lines = content.split('\n')
    return (
      <>
        <div className="v3-main-head">
          <div>
            <div className="v3-kicker">Редактор файла</div>
            <h1 className="v3-title">{file?.name ?? path.split('/').pop() ?? 'Файл'}</h1>
            <div className="v3-subtitle">{path} · {dirtyFiles[path] ? 'есть несохранённые изменения' : 'сохранено'}</div>
          </div>
          <div className="v3-head-meta">
            <button type="button" className="v3-btn" onClick={() => setPreviewFile(path)}>Просмотр</button>
            <button type="button" className="v3-btn v3-btn-primary" onClick={() => saveFile(path)}>Сохранить</button>
          </div>
        </div>
        <section className="v3-card v3-editor-card">
          <div className="v3-card-head">
            <span>Редактор</span>
            <span className="v3-card-meta">{file?.language ?? 'text'} · {lines.length} строк</span>
          </div>
          <div className="v3-editor">
            <div className="v3-line-numbers" aria-hidden="true">
              {lines.map((_, index) => <span key={index}>{index + 1}</span>)}
            </div>
            <textarea
              className="v3-code"
              value={content}
              spellCheck={false}
              onChange={(event) => {
                const next = event.target.value
                setFileContents((previous) => ({ ...previous, [path]: next }))
                setDirtyFiles((previous) => ({ ...previous, [path]: true }))
              }}
            />
          </div>
        </section>
      </>
    )
  }

  const renderChat = () => (
    <>
      <div className="v3-main-head">
        <div>
          <div className="v3-kicker">Сессия</div>
          <h1 className="v3-title">{activeSession?.name ?? 'Чат'}</h1>
          <div className="v3-subtitle">@{activeSessionId} · {activeSession?.role ?? 'агент'}</div>
        </div>
        <div className="v3-head-meta">
          <button type="button" className="v3-btn" onClick={() => openScreen('focus')}>К фокусу задачи</button>
        </div>
      </div>
      <RichChat
        sessionName={activeSession?.name ?? 'Агент'}
        sessionRole={activeSession?.role ?? 'agent'}
        messages={threads[activeSessionId] ?? []}
        busy={Boolean(busySessions[activeSessionId])}
        onSend={(value, attachments) => sendRich(activeSessionId, value, attachments)}
        onStop={() => stopRich(activeSessionId)}
      />
    </>
  )

  const renderKanban = () => (
    <>
      <div className="v3-main-head">
        <div>
          <div className="v3-kicker">Команда</div>
          <h1 className="v3-title">Задачи</h1>
          <div className="v3-subtitle">{kanban.reduce((sum, column) => sum + column.cards.length, 0)} карточек на доске</div>
        </div>
        <div className="v3-head-meta">
          <button type="button" className="v3-btn v3-btn-primary" onClick={() => openCreate('task')}>＋ Новая задача</button>
        </div>
      </div>
      <div className="v3-kanban">
        {kanban.map((column) => (
          <div className="v3-kanban-col" key={column.key}>
            <div className="v3-kanban-col-head">
              <span><i style={{ background: column.dot }} />{column.name}</span>
              <span>{column.cards.length}</span>
            </div>
            {column.cards.map((card) => (
              <div className="v3-kanban-card" key={card.id}>
                <div className="v3-kanban-id">{card.id}</div>
                <div className="v3-kanban-title">{card.title}</div>
                {card.lead && <div className="v3-kanban-lead">{card.lead}</div>}
              </div>
            ))}
          </div>
        ))}
      </div>
    </>
  )

  const renderTeam = () => (
    <>
      <div className="v3-main-head">
        <div>
          <div className="v3-kicker">Команда</div>
          <h1 className="v3-title">Команда и цели</h1>
          <div className="v3-subtitle">Цели, роли и загрузка агентов</div>
        </div>
        <div className="v3-head-meta">
          <button type="button" className="v3-btn v3-btn-primary" onClick={() => openCreate('goal')}>＋ Новая цель</button>
        </div>
      </div>
      <div className="v3-two-col">
        <section className="v3-card v3-list-card">
          <div className="v3-card-head"><span>Цели</span><span className="v3-card-meta">{goals.length}</span></div>
          <div className="v3-list-body">
            {goals.map((goal) => (
              <div className="v3-goal-row" key={goal.id}>
                <div className="v3-goal-row-head"><span>{goal.name}</span><span>{goal.progress}%</span></div>
                <div className="v3-goal-bar"><i style={{ width: `${goal.progress}%` }} /></div>
                <div className="v3-goal-meta">{goal.id} · {goal.meta}</div>
              </div>
            ))}
          </div>
        </section>
        <section className="v3-card v3-list-card">
          <div className="v3-card-head"><span>Агенты</span><span className="v3-card-meta">онлайн</span></div>
          <div className="v3-list-body">
            {TEAM_DATA.map((member) => (
              <div className="v3-team-row" key={member.role} onClick={() => openChat(member.session)}>
                <div className={`v3-avatar v3-avatar-${member.session}`}>{member.role.slice(0, 1)}</div>
                <div className="v3-agent-copy">
                  <div className="v3-agent-name">{member.role}</div>
                  <div className="v3-agent-status"><span className={`v3-status-dot ${member.status}`} />{STATUS_LABEL[member.status] ?? member.status}</div>
                </div>
                <span className="v3-agent-chevron">›</span>
              </div>
            ))}
          </div>
        </section>
      </div>
    </>
  )

  const renderKnowledge = () => {
    const items = knowledgeTab === 'rules' ? rules : skills
    return (
      <>
        <div className="v3-main-head">
          <div>
            <div className="v3-kicker">Знания команды</div>
            <h1 className="v3-title">Правила и скиллы</h1>
            <div className="v3-subtitle">Файлы-источники: правила и навыки, которые используют агенты</div>
          </div>
          <div className="v3-head-meta">
            <button type="button" className="v3-btn v3-btn-primary" onClick={() => openCreate(knowledgeTab === 'rules' ? 'rule' : 'skill')}>
              ＋ {knowledgeTab === 'rules' ? 'Правило' : 'Скилл'}
            </button>
          </div>
        </div>
        <div className="v3-subtabs">
          <button type="button" className={knowledgeTab === 'rules' ? 'active' : ''} onClick={() => setKnowledgeTab('rules')}>Правила ({rules.length})</button>
          <button type="button" className={knowledgeTab === 'skills' ? 'active' : ''} onClick={() => setKnowledgeTab('skills')}>Скиллы ({skills.length})</button>
        </div>
        <div className="v3-knowledge-grid">
          {items.map((item) => (
            <div className="v3-card v3-knowledge-card" key={item.id}>
              <div className="v3-card-head">
                <span>{item.name}</span>
                {item.path && <button type="button" className="v3-link-btn" onClick={() => openFile(item.path!)}>открыть</button>}
              </div>
              <div className="v3-knowledge-body">
                <p>{item.description || 'Без описания'}</p>
                <pre>{item.content.slice(0, 280)}</pre>
              </div>
            </div>
          ))}
        </div>
      </>
    )
  }

  const renderDesign = () => (
    <>
      <div className="v3-main-head">
        <div>
          <div className="v3-kicker">Дизайн</div>
          <h1 className="v3-title">Дизайн-концепты</h1>
          <div className="v3-subtitle">FLUX-направления для DS Studio; текст на странице — кодом</div>
        </div>
      </div>
      <div className="v3-design-grid">
        <figure className="v3-design-card">
          <img src="/design/v3-01-focus-dark.png" alt="FLUX v3-01: тёмный фокус" />
          <figcaption><strong>v3-01</strong> — тёмный центр, кремовые рейлы; взят в основу</figcaption>
        </figure>
        <figure className="v3-design-card">
          <img src="/design/v3-02-focus-light.png" alt="FLUX v3-02: светлый вариант" />
          <figcaption><strong>v3-02</strong> — светлый вариант на будущее</figcaption>
        </figure>
        <figure className="v3-design-card">
          <img src="/design/concept-04-workbench.png" alt="FLUX workbench" />
          <figcaption><strong>Workbench</strong> — универсальный воркбенч</figcaption>
        </figure>
      </div>
    </>
  )

  const renderTools = () => (
    <>
      <div className="v3-main-head">
        <div>
          <div className="v3-kicker">Рабочие инструменты</div>
          <h1 className="v3-title">Инструменты</h1>
          <div className="v3-subtitle">Git, трекер, БД, плагины, сервисы и тесты — демо-данные</div>
        </div>
      </div>
      <div className="v3-subtabs">
        {(['git', 'tracker', 'db', 'plugins', 'services', 'tests'] as const).map((id) => (
          <button key={id} type="button" className={toolTab === id ? 'active' : ''} onClick={() => setToolTab(id)}>
            {id === 'git' ? 'Git' : id === 'tracker' ? 'Трекер' : id === 'db' ? 'БД' : id === 'plugins' ? 'Плагины' : id === 'services' ? 'Сервисы' : 'Тесты'}
          </button>
        ))}
      </div>
      {toolTab === 'git' && (
        <section className="v3-card v3-list-card">
          <div className="v3-card-head"><span>Git · {GIT_DATA.branch}</span><span className="v3-card-meta">↑{GIT_DATA.ahead} ↓{GIT_DATA.behind}</span></div>
          <div className="v3-list-body">
            {GIT_DATA.files.map((file) => (
              <div className="v3-tool-row" key={file.path} onClick={() => openFile(file.path)}><span className={`v3-git-status ${file.status}`}>{file.status}</span><span>{file.path}</span></div>
            ))}
            <div className="v3-tool-note">Commit / Push / Merge — только человек; в прототипе это заглушки.</div>
          </div>
        </section>
      )}
      {toolTab === 'tracker' && (
        <section className="v3-card v3-list-card">
          <div className="v3-card-head"><span>Внешний трекер</span><span className="v3-card-meta">Jira / YouTrack</span></div>
          <div className="v3-list-body">
            {ISSUES_DATA.map((issue) => (
              <div className="v3-tool-row v3-tool-row-col" key={issue.key}>
                <div><strong>{issue.key}</strong> <span className="v3-tool-dim">{issue.status}</span></div>
                <div>{issue.title}</div>
                <div className="v3-tool-dim">{issue.assignee} · {issue.priority}</div>
              </div>
            ))}
          </div>
        </section>
      )}
      {toolTab === 'db' && (
        <section className="v3-card v3-list-card">
          <div className="v3-card-head"><span>Подключения к БД</span><span className="v3-card-meta">read/write</span></div>
          <div className="v3-list-body">
            {DB_DATA.map((db) => (
              <div className="v3-tool-row" key={db.name}><span className={`v3-status-dot ${db.status === 'running' ? 'running' : 'idle'}`} /><span>{db.name}</span><span className="v3-tool-dim">{db.access}</span></div>
            ))}
          </div>
        </section>
      )}
      {toolTab === 'plugins' && (
        <section className="v3-card v3-list-card">
          <div className="v3-card-head"><span>Плагины</span><span className="v3-card-meta">{PLUGIN_DATA.length}</span></div>
          <div className="v3-list-body">
            {PLUGIN_DATA.map((plugin) => (
              <div className="v3-tool-row" key={plugin.name}><span>{plugin.name}</span><span className="v3-tool-dim">{plugin.status}</span></div>
            ))}
          </div>
        </section>
      )}
      {toolTab === 'services' && (
        <section className="v3-card v3-list-card">
          <div className="v3-card-head"><span>Сервисы</span><span className="v3-card-meta">{services.length}</span></div>
          <div className="v3-list-body">
            {services.map((service, index) => (
              <div className="v3-tool-row" key={service.name}>
                <span className={`v3-status-dot ${service.status === 'running' ? 'running' : 'idle'}`} />
                <span>{service.name} :{service.port}</span>
                <span className="v3-tool-dim">{service.status}</span>
                <button type="button" className="v3-link-btn" onClick={() => setServices((previous) => previous.map((item, current) => current === index ? { ...item, status: item.status === 'running' ? 'stopped' : 'running' } : item))}>
                  {service.status === 'running' ? 'стоп' : 'старт'}
                </button>
              </div>
            ))}
          </div>
        </section>
      )}
      {toolTab === 'tests' && (
        <section className="v3-card v3-list-card">
          <div className="v3-card-head"><span>Тесты</span><span className="v3-card-meta">мок-прогон</span></div>
          <div className="v3-list-body">
            <TestTreeView nodes={TEST_DATA} />
          </div>
        </section>
      )}
    </>
  )

  const renderTests = () => {
    const results = countTestResults(TEST_DATA)
    return (
      <>
        <div className="v3-main-head">
          <div>
            <div className="v3-kicker">Проверка</div>
            <h1 className="v3-title">Тесты</h1>
            <div className="v3-subtitle">Дерево пакетов и тестов · как в макете</div>
          </div>
          <div className="v3-head-meta">
            <button type="button" className="v3-btn v3-btn-primary" onClick={() => undefined}>▶ Запустить все</button>
          </div>
        </div>
        <div className="v3-test-summary">
          <span className="v3-test-pill"><strong>{results.passed}</strong> прошли</span>
          <span className="v3-test-pill failed"><strong>{results.failed}</strong> упал</span>
          <span className="v3-test-pill running"><strong>{results.running}</strong> выполняется</span>
          <span className="v3-test-pill"><strong>{results.skipped}</strong> пропущено</span>
        </div>
        <section className="v3-card v3-test-card">
          <div className="v3-card-head"><span>Дерево тестов</span><span className="v3-card-meta">go test ./...</span></div>
          <TestTreeView nodes={TEST_DATA} />
        </section>
      </>
    )
  }

  const renderActivity = () => (
    <>
      <div className="v3-main-head">
        <div>
          <div className="v3-kicker">Лента</div>
          <h1 className="v3-title">Активность</h1>
          <div className="v3-subtitle">Что делают агенты и команда</div>
        </div>
      </div>
      <section className="v3-card v3-list-card">
        <div className="v3-list-body">
          {[
            ['10:23', 'Исполнитель', 'Добавил проверку и готов к ревью ORD-123'],
            ['10:18', 'Ревьювер', 'Оставил комментарий к ORD-124'],
            ['10:15', 'Оркестратор', 'Передал ORD-124 на ревью'],
            ['10:06', 'Исполнитель', 'Взял ORD-123 в работу'],
            ['10:03', 'Аналитик', 'Создал три задачи для команды'],
          ].map(([time, author, message]) => (
            <div className="v3-activity-row" key={`${time}-${author}`}>
              <span className="v3-activity-time">{time}</span>
              <span className="v3-activity-author">{author}</span>
              <span>{message}</span>
            </div>
          ))}
        </div>
      </section>
    </>
  )

  const renderSettings = () => (
    <>
      <div className="v3-main-head">
        <div>
          <div className="v3-kicker">Настройки</div>
          <h1 className="v3-title">Настройки</h1>
          <div className="v3-subtitle">Параметры прототипа; изменения не сохраняются на сервер</div>
        </div>
      </div>
      <section className="v3-card v3-list-card">
        <div className="v3-list-body v3-settings-form">
          <label>Модель по умолчанию<input defaultValue="local/ollama · qwen2.5-coder" /></label>
          <label>Лимит WIP<input defaultValue="3" /></label>
          <label>Бюджет, токенов в сутки<input defaultValue="100000" /></label>
          <label>Воркспейс по умолчанию<input defaultValue="Backend / Service1" /></label>
          <div className="v3-setting-toggle"><span>Тёмная тема</span><input type="checkbox" defaultChecked /></div>
          <div className="v3-setting-toggle"><span>Требовать одобрение на merge</span><input type="checkbox" defaultChecked disabled /></div>
          <button type="button" className="v3-btn v3-btn-primary" onClick={() => setModal(null)}>Сохранить (демо)</button>
        </div>
      </section>
    </>
  )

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
            <input
              aria-label="Поиск"
              placeholder="Поиск и команды… (⌘K)"
              readOnly
              onFocus={() => openCreate('palette')}
              onClick={() => openCreate('palette')}
            />
          </label>
          <div className="v3-top-right">
            <div className="v3-top-goal">
              <span>Цель</span>
              <strong>60%</strong>
            </div>
            <button type="button" className="v3-top-action" onClick={() => openCreate('task')}>＋ Задача</button>
            <div className="v3-avatar v3-avatar-user">В</div>
          </div>
        </header>

        <div className="v3-body">
          <nav className="v3-rail" aria-label="Разделы">
            {NAV.map((item) => (
              <button
                key={item.id}
                type="button"
                className={`v3-nav-item ${activeNav === item.id ? 'active' : ''}`}
                onClick={() => openScreen(item.id)}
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
                onSelectSession={openChat}
                onOpenFile={openFile}
                onOpenScreen={openScreen}
              />
            </div>

            <div className="v3-project-foot">
              <div className="v3-foot-label">Правила и скиллы</div>
              <div className="v3-foot-value">команда · 5 файлов</div>
            </div>
          </aside>

          <main className="v3-main">
            {renderTabs()}
            {activeKind === 'focus' ? (
              <>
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

            <RichChat
              sessionName={activeSession?.name ?? 'Агент'}
              sessionRole={activeSession?.role ?? 'agent'}
              messages={threads[activeSessionId] ?? []}
              busy={Boolean(busySessions[activeSessionId])}
              compact
              onSend={(value, attachments) => sendRich(activeSessionId, value, attachments)}
              onStop={() => stopRich(activeSessionId)}
            />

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
              </>
            ) : activeKind === 'editor' ? renderEditor() : activeKind === 'chat' ? renderChat() : activeKind === 'kanban' ? renderKanban() : activeKind === 'team' ? renderTeam() : activeKind === 'rules' ? renderKnowledge() : activeKind === 'design' ? renderDesign() : activeKind === 'tools' ? renderTools() : activeKind === 'tests' ? renderTests() : activeKind === 'activity' ? renderActivity() : renderSettings()}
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
                <div className="v3-agent" key={member.role} onClick={() => openChat(member.session)}>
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


      {modal && (
        <div className="v3-modal-backdrop" onClick={closeModal}>
          <div
            className={`v3-modal ${modal === 'palette' ? 'v3-palette-modal' : ''}`}
            role="dialog"
            aria-modal="true"
            onClick={(event) => event.stopPropagation()}
          >
            {modal === 'palette' ? (
              <>
                <div className="v3-modal-head">
                  <div>
                    <div className="v3-kicker">Навигация и действия</div>
                    <div className="v3-modal-title">Команды</div>
                  </div>
                  <button type="button" className="v3-modal-close" onClick={closeModal} aria-label="Закрыть">×</button>
                </div>
                <div className="v3-palette-search">
                  <Icon name="search" size={15} />
                  <input
                    autoFocus
                    value={form.title}
                    onChange={(event) => setForm((previous) => ({ ...previous, title: event.target.value }))}
                    placeholder="Экран, файл или действие..."
                  />
                </div>
                <div className="v3-palette-list">
                  {[
                    { label: 'Фокус задачи', hint: 'экран', run: () => openScreen('focus') },
                    { label: 'Задачи / канбан', hint: 'экран', run: () => openScreen('kanban') },
                    { label: 'Команда и цели', hint: 'экран', run: () => openScreen('team') },
                    { label: 'Правила и скиллы', hint: 'экран', run: () => openScreen('rules') },
                    { label: 'Дизайн', hint: 'экран', run: () => openScreen('design') },
                    { label: 'Инструменты', hint: 'экран', run: () => openScreen('tools') },
                    { label: 'Лента активности', hint: 'экран', run: () => openScreen('activity') },
                    { label: 'Настройки', hint: 'экран', run: () => openScreen('settings') },
                    { label: 'Новая задача', hint: 'действие', run: () => openCreate('task') },
                    { label: 'Новая цель', hint: 'действие', run: () => openCreate('goal') },
                    { label: 'Новое правило', hint: 'действие', run: () => openCreate('rule') },
                    { label: 'Новый скилл', hint: 'действие', run: () => openCreate('skill') },
                    ...Object.keys(FILES_DATA).slice(0, 8).map((path) => ({
                      label: FILES_DATA[path].name,
                      hint: 'файл',
                      run: () => openFile(path),
                    })),
                    ...SESSION_ORDER.map((sessionId) => ({
                      label: SESSIONS_DATA[sessionId]?.name ?? sessionId,
                      hint: 'чат',
                      run: () => openChat(sessionId),
                    })),
                  ]
                    .filter((item) => item.label.toLowerCase().includes(form.title.trim().toLowerCase()))
                    .map((item, index) => (
                      <button
                        type="button"
                        key={`${item.label}-${index}`}
                        className="v3-palette-row"
                        onClick={() => {
                          closeModal()
                          item.run()
                        }}
                      >
                        <span>{item.label}</span>
                        <span className="v3-palette-hint">{item.hint}</span>
                      </button>
                    ))}
                </div>
              </>
            ) : (
              <>
                <div className="v3-modal-head">
                  <div>
                    <div className="v3-kicker">
                      {modal === 'rule' ? 'Правило' : modal === 'skill' ? 'Скилл' : modal === 'goal' ? 'Цель' : 'Задача'}
                    </div>
                    <div className="v3-modal-title">
                      {modal === 'rule' ? 'Новое правило' : modal === 'skill' ? 'Новый скилл' : modal === 'goal' ? 'Новая цель' : 'Новая задача'}
                    </div>
                  </div>
                  <button type="button" className="v3-modal-close" onClick={closeModal} aria-label="Закрыть">×</button>
                </div>
                <div className="v3-modal-body">
                  <label className="v3-field">
                    Название
                    <input
                      autoFocus
                      value={form.title}
                      onChange={(event) => setForm((previous) => ({ ...previous, title: event.target.value }))}
                      placeholder={modal === 'goal' ? 'Например, Order API v2' : modal === 'task' ? 'Что нужно сделать' : 'Название'}
                    />
                  </label>
                  {modal === 'task' ? (
                    <label className="v3-field">
                      Колонка
                      <select value={form.column} onChange={(event) => setForm((previous) => ({ ...previous, column: event.target.value }))}>
                        {kanban.map((column) => <option key={column.key} value={column.key}>{column.name}</option>)}
                      </select>
                    </label>
                  ) : (
                    <label className="v3-field">
                      Описание
                      <input
                        value={form.description}
                        onChange={(event) => setForm((previous) => ({ ...previous, description: event.target.value }))}
                        placeholder="Коротко о сути"
                      />
                    </label>
                  )}
                  {(modal === 'rule' || modal === 'skill') && (
                    <label className="v3-field">
                      Содержимое (Markdown)
                      <textarea
                        rows={8}
                        value={form.content}
                        onChange={(event) => setForm((previous) => ({ ...previous, content: event.target.value }))}
                        placeholder="# Название&#10;&#10;Текст правила или скилла"
                      />
                    </label>
                  )}
                </div>
                <div className="v3-modal-actions">
                  <button type="button" className="v3-btn" onClick={closeModal}>Отмена</button>
                  <button type="button" className="v3-btn v3-btn-primary" disabled={!form.title.trim()} onClick={submitForm}>
                    Создать
                  </button>
                </div>
              </>
            )}
          </div>
        </div>
      )}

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
            <pre className="v3-modal-code">{fileContents[previewFile] ?? FILES_DATA[previewFile].content}</pre>
            <div className="v3-modal-hint">Превью файла из мока; редактор — следующий шаг.</div>
          </div>
        </div>
      )}
    </div>
  )
}
