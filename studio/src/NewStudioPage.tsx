import { useEffect, useMemo, useRef, useState, type Dispatch, type MouseEvent, type SetStateAction } from 'react'
import './new-studio.css'
import { RichChat } from './RichChat'
import { CodeEditor } from './CodeEditor'
import { loadStore, saveStore, type StorageBackend } from './storage'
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
import type { ChatMessage, FileInfo, Goal, KanbanColumn, Service, SessionsMap, TeamMember } from './types'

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
  | 'plus'
  | 'mcp'
  | 'stats'
type Approval = 'pending' | 'approved' | 'rejected'
type ScreenKind = 'focus' | 'editor' | 'chat' | 'kanban' | 'team' | 'tests' | 'rules' | 'design' | 'tools' | 'mcp' | 'stats' | 'activity' | 'settings'
type AppTab = { id: string; kind: ScreenKind; title: string; file?: string; sessionId?: string }
type ModalKind = 'rule' | 'skill' | 'goal' | 'task' | 'palette' | 'project' | 'workspace' | 'bot' | 'mcp' | 'analysis'
type ProjectEntry = { name: string; workspaces: string[]; description?: string; idea?: string; directory?: string }
type WorkspaceProposal = { id: string; name: string; folder: string; description: string; team: string[] }
type ProjectAnalysis = { project: string; idea: string; proposals: WorkspaceProposal[] }
type PaletteItem = { label: string; hint: string; run: () => void }
type StoredState = {
  version?: number
  projects?: ProjectEntry[]
  project?: string
  workspace?: string
  workspaceFolders?: Record<string, string>
  teamsByWorkspace?: Record<string, TeamMember[]>
  extraSessions?: Record<string, { name: string; role: string; status: string }>
  goalsByWorkspace?: Record<string, Goal[]>
  rulesByWorkspace?: Record<string, KnowledgeItem[]>
  skillsByWorkspace?: Record<string, KnowledgeItem[]>
  kanbanByWorkspace?: Record<string, KanbanColumn[]>
  servicesByWorkspace?: Record<string, Service[]>
  mcpByWorkspace?: Record<string, McpServer[]>
  threads?: Record<string, RichMessage[]>
  fileContents?: Record<string, string>
  dirtyFiles?: Record<string, boolean>
  approval?: Approval
  theme?: 'dark' | 'light'
  language?: 'ru' | 'en'
  treeOpen?: boolean
  selectedFile?: string
  openNodes?: string[]
  tabs?: AppTab[]
  activeTabId?: string
  activeNav?: ScreenKind
  activeSessionId?: string
  rightTab?: RightRailTab
  bottomOpen?: boolean
  terminalTab?: TerminalTab
  terminalLines?: string[]
  knowledgeTab?: 'rules' | 'skills'
  toolTab?: 'git' | 'tracker' | 'db' | 'plugins' | 'services' | 'tests'
}
type RightRailTab = 'team' | 'git' | 'tracker' | 'db' | 'plugins'
type TerminalTab = 'terminal' | 'problems' | 'output'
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
  plus: <path d="M12 5v14M5 12h14" />,
  mcp: (
    <>
      <path d="M9 3v6M15 3v6M7 9h10v4a5 5 0 0 1-10 0V9Z" />
      <path d="M12 18v3" />
    </>
  ),
  stats: (
    <>
      <path d="M4 20V10M10 20V4M16 20v-7M22 20H2" />
    </>
  ),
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
  { id: 'mcp', label: 'MCP', icon: 'mcp' },
  { id: 'stats', label: 'Статистика', icon: 'stats' },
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
  mcp: 'MCP',
  stats: 'Статистика',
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
const WORKSPACE_FOLDERS: Record<string, string> = {
  'Backend / Service1': '~/projects/ozon/backend/service1',
  'Backend / Service2': '~/projects/ozon/backend/service2',
  Frontend: '~/projects/ozon/frontend',
  Devops: '~/projects/ozon/devops',
}

type TreeKind = 'project' | 'folder' | 'file' | 'session' | 'kanban' | 'action'
type TreeAction = 'goal' | 'rule' | 'skill' | 'bot' | 'mcp' | 'workspace' | 'project'
type McpTransport = 'stdio' | 'sse' | 'http'
type McpServer = { id: string; name: string; transport: McpTransport; target: string; status: 'connected' | 'disconnected'; tools: string[] }

interface TreeNode {
  id: string
  label: string
  kind: TreeKind
  path?: string
  sessionId?: string
  badge?: string
  active?: boolean
  action?: TreeAction
  workspace?: string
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

const ADD_ACTIONS: { action: TreeAction; label: string; icon: IconName; scope: 'workspace' | 'project' }[] = [
  { action: 'goal', label: 'Цель команде', icon: 'focus', scope: 'workspace' },
  { action: 'rule', label: 'Правило команде', icon: 'file', scope: 'workspace' },
  { action: 'skill', label: 'Скилл команде', icon: 'file', scope: 'workspace' },
  { action: 'bot', label: 'Донайм бота', icon: 'team', scope: 'workspace' },
  { action: 'mcp', label: 'MCP-сервер', icon: 'mcp', scope: 'workspace' },
  { action: 'workspace', label: 'Воркспейс', icon: 'folder', scope: 'project' },
  { action: 'project', label: 'Проект', icon: 'project', scope: 'project' },
]

const EN: Record<string, string> = {
  'Фокус': 'Focus', 'Код': 'Code', 'Задачи': 'Tasks', 'Команда': 'Team', 'Тесты': 'Tests',
  'Правила': 'Rules', 'Дизайн': 'Design', 'Инструменты': 'Tools', 'Лента': 'Activity', 'Настройки': 'Settings',
  'Добавить': 'Add', 'Файл': 'File', 'Чат': 'Chat', 'Команда и цели': 'Team & goals',
  'Правила и скиллы': 'Rules & skills', 'Фокус задачи': 'Task focus',
  'Проект': 'Project', 'Рабочее пространство': 'Workspace', 'Дерево проекта': 'Project tree',
  'Спрятать': 'Hide', 'Показать': 'Show', 'Воркспейс': 'Workspace', 'Цель': 'Goal',
  'Цель не задана': 'No goal', 'Нет активной цели': 'No active goal', 'Создайте цель в «Команде»': 'Create a goal in Team',
  'Команда не создана': 'Team not created', 'Создать команду': 'Create team',
  'Команда для этого воркспейса ещё не создана.': 'Team for this workspace is not created yet.',
  'Донайм': 'Hire', 'Нужно ваше решение': 'Needs your decision',
  'Слияние task/ORD-123 в main': 'Merge task/ORD-123 into main',
  'Агент подготовил изменения. Merge и push выполняет только человек.': 'The agent prepared changes. Merge and push are done by a human.',
  'Одобрить': 'Approve', 'Отклонить': 'Reject',
  'Прототип: действие не отправляется на сервер.': 'Prototype: the action is not sent to the server.',
  'Для этого воркспейса нет ожидающих решений.': 'No pending decisions for this workspace.',
  'Трекер': 'Tracker', 'БД': 'DB', 'Плагины': 'Plugins',
  'Поиск по проекту... (⌘K)': 'Search project... (⌘K)', '＋ Задача': '＋ Task',
  'Проект, команды, файлы и действия': 'Project, teams, files and actions', 'Поиск': 'Search',
  'Экран, файл, проект, воркспейс, команда, действие...': 'Screen, file, project, workspace, team, action...',
  'Действия — это операции; команда — это агенты воркспейса.': 'Actions are operations; a team is the workspace agents.',
  'Файл, проект... или > действия, # текст, @ символы': 'File, project... or > actions, # text, @ symbols',
  'Ничего не найдено': 'Nothing found', 'Режим действий: введите название команды.': 'Actions mode: type a command name.',
  'Поиск по тексту файлов.': 'Search text in files.', 'Символы текущего файла.': 'Symbols in the current file.',
  '> — действия, # — текст в файлах, @ — символы. Команда — это агенты воркспейса.': '> — actions, # — text in files, @ — symbols. A team is the workspace agents.',
  'текст': 'text', 'символ': 'symbol',
  'проект': 'project', 'воркспейс': 'workspace', 'команда': 'team', 'агент': 'agent', 'экран': 'screen', 'действие': 'action', 'файл': 'file', 'чат': 'chat',
  'Цель команде': 'Team goal', 'Правило команде': 'Team rule', 'Скилл команде': 'Team skill',
  'Донайм бота': 'Hire bot', 'MCP-сервер': 'MCP server',
  'Параметры прототипа; изменения не сохраняются на сервер': 'Prototype settings; changes are not saved to the server',
  'Модель по умолчанию': 'Default model', 'Лимит WIP': 'WIP limit',
  'Бюджет, токенов в сутки': 'Daily token budget', 'Воркспейс по умолчанию': 'Default workspace',
  'Тёмная тема': 'Dark theme', 'Требовать одобрение на merge': 'Require approval for merge',
  'Сохранить (демо)': 'Save (demo)', 'Язык интерфейса': 'Interface language',
  'Цветовая схема': 'Color scheme', 'Тёмная': 'Dark', 'Светлая': 'Light',
  'Русский': 'Russian', 'English': 'English',
  'Редактор файла': 'File editor', 'Просмотр': 'Preview', 'Сохранить': 'Save',
  'Редактор': 'Editor', 'Сессия': 'Session', 'К фокусу задачи': 'Back to task focus',
  '＋ Новая задача': '＋ New task', '＋ Новая цель': '＋ New goal', 'Знания команды': 'Team knowledge',
  'Дизайн-концепты': 'Design concepts', 'Интеграции': 'Integrations', '＋ Подключить MCP': '＋ Connect MCP',
  'Рабочие инструменты': 'Work tools', 'Проверка': 'Verification', '▶ Запустить все': '▶ Run all',
  'Активность': 'Activity', 'Нет активной задачи': 'No active task', 'Аналитик': 'Analyst',
  'Выбрать папку': 'Choose folder', 'Отмена': 'Cancel', 'Создать': 'Create', 'Позже': 'Later',
  'Навигация и действия': 'Navigation and actions', 'Команды': 'Commands', 'Новая задача': 'New task',
  'Новая цель': 'New goal', 'Новое правило': 'New rule', 'Новый скилл': 'New skill',
  'Новый проект': 'New project', 'Новый воркспейс': 'New workspace', 'Нанять бота': 'Hire bot',
  'Подключить MCP': 'Connect MCP', 'Название': 'Name', 'Описание': 'Description', 'Идея': 'Idea',
  'Каталог на диске': 'Catalog on disk', 'Папка на диске': 'Folder on disk', 'Транспорт': 'Transport',
  'Команда или URL': 'Command or URL',
  'В воркспейс': 'Into workspace', 'В проект': 'Into project',
  'Хранилище': 'Storage', 'Недоступно': 'Unavailable',
  'Статистика': 'Statistics', 'Подпроекты': 'Subprojects', 'Средний прогресс целей': 'Average goal progress',
  'Воркспейсов': 'Workspaces', 'Агентов': 'Agents', 'Целей': 'Goals', 'Задач': 'Tasks',
  'Подключённых MCP': 'Connected MCP', 'Исполнитель': 'Assignee', 'Не назначен': 'Unassigned', 'Колонка': 'Column',
  'Прогресс': 'Progress', 'Нет воркспейсов': 'No workspaces', 'Воркспейс и команда': 'Workspace & team', 'Выбрать проект': 'Choose project',
  'Цель для команды': 'Goal for team', 'Правило для команды': 'Rule for team', 'Скилл для команды': 'Skill for team',
  'Бот для команды': 'Bot for team', 'MCP для воркспейса': 'MCP for workspace', 'Задача для воркспейса': 'Task for workspace',
  'агентов': 'agents', 'не создана': 'not created',
}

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
                { id: 'team-add-goal', label: '＋ Цель', kind: 'action', action: 'goal' },
                { id: 'team-add-bot', label: '＋ Донайм бота', kind: 'action', action: 'bot' },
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
                { id: 'knowledge-add-rule', label: '＋ Правило', kind: 'action', action: 'rule' },
                { id: 'knowledge-add-skill', label: '＋ Скилл', kind: 'action', action: 'skill' },
              ],
            },
          ],
        },
        { id: 'service2', label: 'Service2', kind: 'folder', workspace: 'Backend / Service2' },
      ],
    },
    { id: 'frontend', label: 'Frontend', kind: 'folder', workspace: 'Frontend' },
    { id: 'devops', label: 'Devops', kind: 'folder', workspace: 'Devops', children: [{ id: 'deploy', label: 'Deploy', kind: 'folder' }] },
  ],
}

const slug = (value: string): string => value.toLowerCase().replace(/[^a-z0-9а-я]+/gi, '-').replace(/^-+|-+$/g, '') || 'item'

const workspaceNode = (workspaceName: string, index: number): TreeNode => ({
  id: `ws-${index}-${slug(workspaceName)}`,
  label: workspaceName,
  kind: 'folder',
  workspace: workspaceName,
  children: [
    { id: `ws-${index}-${slug(workspaceName)}-kanban`, label: 'Kanban', kind: 'kanban', badge: '0' },
    { id: `ws-${index}-${slug(workspaceName)}-src`, label: 'src', kind: 'folder' },
    {
      id: `ws-${index}-${slug(workspaceName)}-team`,
      label: 'Команда',
      kind: 'folder',
      children: [
        { id: `ws-${index}-${slug(workspaceName)}-team-goal`, label: '＋ Цель', kind: 'action', action: 'goal' },
        { id: `ws-${index}-${slug(workspaceName)}-team-bot`, label: '＋ Донайм бота', kind: 'action', action: 'bot' },
      ],
    },
    {
      id: `ws-${index}-${slug(workspaceName)}-knowledge`,
      label: 'Правила и скиллы',
      kind: 'folder',
      children: [
        { id: `ws-${index}-${slug(workspaceName)}-rule`, label: '＋ Правило', kind: 'action', action: 'rule' },
        { id: `ws-${index}-${slug(workspaceName)}-skill`, label: '＋ Скилл', kind: 'action', action: 'skill' },
      ],
    },
  ],
})


const STATIC_WORKSPACES = ['Backend / Service1', 'Backend / Service2', 'Frontend', 'Devops']

const buildProjectTree = (projectName: string, workspaces: string[]): TreeNode => {
  if (projectName === 'ОЗОН') {
    const extras = workspaces.filter((name) => !STATIC_WORKSPACES.includes(name))
    return {
      ...PROJECT_TREE,
      children: [
        ...(PROJECT_TREE.children ?? []),
        ...extras.map((name, index) => workspaceNode(name, index)),
      ],
    }
  }
  return {
    id: 'project',
    label: projectName,
    kind: 'project',
    children: workspaces.map((name, index) => workspaceNode(name, index)),
  }
}

const rootWorkspaceName = (projectName: string): string => `Root / ${projectName}`

const analyzeIdea = (idea: string, projectName: string, directory: string): WorkspaceProposal[] => {
  const lower = idea.toLowerCase()
  const baseFolder = directory || `~/projects/${slug(projectName)}`
  const proposals: WorkspaceProposal[] = [
    {
      id: 'proposal-api',
      name: 'Backend / API',
      folder: `${baseFolder}/backend-api`,
      description: 'Серверная часть, API, хранение данных и бизнес-логика',
      team: ['Аналитик', 'Исполнитель', 'Ревьювер'],
    },
    {
      id: 'proposal-ui',
      name: 'Frontend / UI',
      folder: `${baseFolder}/frontend-ui`,
      description: 'Пользовательский интерфейс, сценарии и визуальная часть',
      team: ['Аналитик', 'Исполнитель', 'Дизайнер'],
    },
    {
      id: 'proposal-infra',
      name: 'DevOps / Infra',
      folder: `${baseFolder}/devops-infra`,
      description: 'Сборка, окружения, деплой и мониторинг',
      team: ['Исполнитель', 'SRE'],
    },
  ]
  if (/оплат|платеж|payment|биллинг|billing/.test(lower)) {
    proposals.push({
      id: 'proposal-payments',
      name: 'Backend / Payments',
      folder: `${baseFolder}/backend-payments`,
      description: 'Платежи, биллинг и интеграции с платёжными провайдерами',
      team: ['Аналитик', 'Исполнитель', 'Тестировщик'],
    })
  }
  if (/доставк|delivery|логист/.test(lower)) {
    proposals.push({
      id: 'proposal-delivery',
      name: 'Backend / Delivery',
      folder: `${baseFolder}/backend-delivery`,
      description: 'Доставка, маршруты и статусы заказов',
      team: ['Аналитик', 'Исполнитель', 'Тестировщик'],
    })
  }
  if (/аналит|отч[её]т|дашборд|dashboard/.test(lower)) {
    proposals.push({
      id: 'proposal-analytics',
      name: 'Аналитика / Отчёты',
      folder: `${baseFolder}/analytics`,
      description: 'Метрики, отчёты и витрины данных',
      team: ['Аналитик', 'Исполнитель'],
    })
  }
  return proposals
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
const EMPTY_KANBAN: KanbanColumn[] = COLUMNS_DATA.map((column) => ({ ...column, cards: [] }))

function workspaceSetter<T>(
  setMap: Dispatch<SetStateAction<Record<string, T[]>>>,
  workspace: string,
  fallback: T[] = [],
): Dispatch<SetStateAction<T[]>> {
  return (value) => {
    setMap((previous) => {
      const current = previous[workspace] ?? fallback
      const next = typeof value === 'function' ? (value as (previous: T[]) => T[])(current) : value
      return { ...previous, [workspace]: next }
    })
  }
}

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
const TEAM_DATA = TEAM as unknown as TeamMember[]
const TEAM_ROLES = ['Оркестратор', 'Исполнитель', 'Ревьювер', 'Тестировщик', 'Дизайнер', 'Аналитик', 'Менеджер', 'SRE']
const MCP_INITIAL: McpServer[] = [
  { id: 'mcp-filesystem', name: 'filesystem', transport: 'stdio', target: 'npx -y @modelcontextprotocol/server-filesystem .', status: 'connected', tools: ['read_file', 'write_file', 'list_dir'] },
  { id: 'mcp-github', name: 'github', transport: 'sse', target: 'https://mcp.github.local/sse', status: 'connected', tools: ['search_code', 'create_issue'] },
  { id: 'mcp-postgres', name: 'postgres', transport: 'stdio', target: 'mcp-server-postgres', status: 'disconnected', tools: ['query', 'describe'] },
]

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
  onAction,
  activeWorkspace,
  onSelectWorkspace,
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
  onAction: (action: TreeAction) => void
  activeWorkspace: string
  onSelectWorkspace: (workspace: string) => void
}) {
  const hasChildren = Boolean(node.children?.length)
  const isOpen = openNodes.has(node.id)
  const session = node.sessionId ? SESSIONS_DATA[node.sessionId] : undefined
  const label = node.label || session?.name || 'Сессия'
  const selected =
    (node.kind === 'file' && node.path === selectedFile) ||
    (node.kind === 'session' && node.sessionId === activeSessionId) ||
    (Boolean(node.workspace) && node.workspace === activeWorkspace)
  const folderActive = node.kind === 'folder' && node.id === activeWorkspaceId

  const handleClick = () => {
    if (node.kind === 'file' && node.path) onOpenFile(node.path)
    else if (node.kind === 'session' && node.sessionId) onSelectSession(node.sessionId)
    else if (node.kind === 'kanban') onOpenScreen('kanban')
    else if (node.kind === 'action' && node.action) onAction(node.action)
    else if (node.workspace) {
      onSelectWorkspace(node.workspace)
      if (!isOpen && hasChildren) onToggle(node.id)
    }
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
        title={node.workspace ? `Воркспейс: ${node.workspace}` : node.kind === 'kanban' ? 'Канбан: 4 задачи' : label}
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
                      : node.kind === 'action'
                        ? 'plus'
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
          onAction={onAction}
          activeWorkspace={activeWorkspace}
          onSelectWorkspace={onSelectWorkspace}
        />
      ))}
    </>
  )
}

export default function NewStudioPage() {
  const [activeNav, setActiveNav] = useState<ScreenKind>('editor')
  const [treeOpen, setTreeOpen] = useState(true)
  const tr = (text: string) => language === 'en' ? (EN[text] ?? text) : text
  const [projects, setProjects] = useState<ProjectEntry[]>([{
    name: 'ОЗОН',
    workspaces: [...WORKSPACE_OPTIONS],
    description: 'Маркетплейс: заказы, доставка и платежи',
    idea: 'Маркетплейс с заказами, оплатой и доставкой',
    directory: '~/projects/ozon',
  }])
  const [project, setProject] = useState('ОЗОН')
  const [workspace, setWorkspace] = useState('Backend / Service1')
  const [theme, setTheme] = useState<'dark' | 'light'>(() => {
    try { return localStorage.getItem('ds-theme') === 'light' ? 'light' : 'dark' } catch { return 'dark' }
  })
  const [language, setLanguage] = useState<'ru' | 'en'>(() => {
    try { return localStorage.getItem('ds-language') === 'en' ? 'en' : 'ru' } catch { return 'ru' }
  })
  const [addMenuOpen, setAddMenuOpen] = useState(false)
  const [addMenuPos, setAddMenuPos] = useState<{ top: number; left: number } | null>(null)
  const [hydrated, setHydrated] = useState(false)
  const [storageBackend, setStorageBackend] = useState<StorageBackend | 'loading'>('loading')
  const [workspaceFolders, setWorkspaceFolders] = useState<Record<string, string>>(() => ({ ...WORKSPACE_FOLDERS }))
  const [projectAnalysis, setProjectAnalysis] = useState<ProjectAnalysis | null>(null)
  const [selectedProposals, setSelectedProposals] = useState<string[]>([])
  const [teamsByWorkspace, setTeamsByWorkspace] = useState<Record<string, TeamMember[]>>(() => ({ 'Backend / Service1': TEAM_DATA.map((member) => ({ ...member })) }))
  const [extraSessions, setExtraSessions] = useState<Record<string, { name: string; role: string; status: string }>>({})
  const [rightTab, setRightTab] = useState<RightRailTab>('team')
  const [bottomOpen, setBottomOpen] = useState(true)
  const [terminalTab, setTerminalTab] = useState<TerminalTab>('terminal')
  const [terminalInput, setTerminalInput] = useState('')
  const [terminalLines, setTerminalLines] = useState<string[]>([
    '$ go test ./...',
    'ok  github.com/ozon/service1/src  2.14s',
    'FAIL github.com/ozon/service1/tests/integration [build failed]',
    '$ go build ./...',
    '✓ build succeeded',
    '$ go run main.go',
    'Starting server on :8080...',
  ])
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
  const [goalsByWorkspace, setGoalsByWorkspace] = useState<Record<string, Goal[]>>(() => ({
    'Backend / Service1': GOALS_DATA.map((goal) => ({ ...goal })),
  }))
  const [rulesByWorkspace, setRulesByWorkspace] = useState<Record<string, KnowledgeItem[]>>(() => ({
    'Backend / Service1': knowledgeFromPaths(RULE_PATHS),
  }))
  const [skillsByWorkspace, setSkillsByWorkspace] = useState<Record<string, KnowledgeItem[]>>(() => ({
    'Backend / Service1': knowledgeFromPaths(SKILL_PATHS),
  }))
  const [kanbanByWorkspace, setKanbanByWorkspace] = useState<Record<string, KanbanColumn[]>>(() => ({
    'Backend / Service1': COLUMNS_DATA.map((column) => ({ ...column, cards: [...column.cards] })),
  }))
  const [servicesByWorkspace, setServicesByWorkspace] = useState<Record<string, Service[]>>(() => ({
    'Backend / Service1': SERVICES_DATA.map((service) => ({ ...service })),
  }))
  const [mcpByWorkspace, setMcpByWorkspace] = useState<Record<string, McpServer[]>>(() => ({
    'Backend / Service1': MCP_INITIAL.map((server) => ({ ...server, tools: [...server.tools] })),
  }))
  const [modal, setModal] = useState<ModalKind | null>(null)
  const [form, setForm] = useState({ title: '', description: '', content: '', column: 'backlog', role: 'Исполнитель', transport: 'stdio', idea: '', folder: '', team: [] as string[], assignee: '' })
  const folderInputRef = useRef<HTMLInputElement>(null)
  const [knowledgeTab, setKnowledgeTab] = useState<'rules' | 'skills'>('rules')
  const [toolTab, setToolTab] = useState<'git' | 'tracker' | 'db' | 'plugins' | 'services' | 'tests'>('git')
  const messagesRef = useRef<HTMLDivElement>(null)
  const sessionInfo = (id: string) => SESSIONS_DATA[id] ?? extraSessions[id]
  const activeSession = sessionInfo(activeSessionId)
  const projectOptions = projects.map((item) => item.name)
  const workspaceOptions = projects.find((item) => item.name === project)?.workspaces ?? []
  const teamMembers = teamsByWorkspace[workspace] ?? []
  const focusSessionId = teamMembers.find((member) => member.session === 'executor')?.session ?? teamMembers[0]?.session ?? ''
  const goals = goalsByWorkspace[workspace] ?? []
  const rules = rulesByWorkspace[workspace] ?? []
  const skills = skillsByWorkspace[workspace] ?? []
  const kanban = kanbanByWorkspace[workspace] ?? EMPTY_KANBAN
  const services = servicesByWorkspace[workspace] ?? []
  const mcpServers = mcpByWorkspace[workspace] ?? []
  const setMcpServers = workspaceSetter(setMcpByWorkspace, workspace)
  const primaryGoal = goals.find((goal) => goal.status === 'active') ?? goals[0]
  const hasFocusTask = workspace === 'Backend / Service1'
  const setGoals = workspaceSetter(setGoalsByWorkspace, workspace)
  const setRules = workspaceSetter(setRulesByWorkspace, workspace)
  const setSkills = workspaceSetter(setSkillsByWorkspace, workspace)
  const setKanban = workspaceSetter(setKanbanByWorkspace, workspace, EMPTY_KANBAN)
  const setServices = workspaceSetter(setServicesByWorkspace, workspace)
  const projectTree = buildProjectTree(project, workspaceOptions)
  const activeWorkspaceId = WORKSPACE_NODE_IDS[workspace] ?? `ws-${workspaceOptions.indexOf(workspace)}-${slug(workspace)}`
  const messages = messagesBySession[activeSessionId] ?? []
  const activeTab = tabs.find((tab) => tab.id === activeTabId) ?? tabs[0]
  const activeKind = activeTab?.kind ?? 'focus'

  useEffect(() => {
    const element = messagesRef.current
    if (element) element.scrollTop = element.scrollHeight
  }, [activeSessionId, messages.length, activeTabId])

  useEffect(() => {
    let cancelled = false
    void loadStore<StoredState>().then(({ data, backend }) => {
      if (cancelled) return
      setStorageBackend(backend)
      if (data) {
        if (data.projects?.length) setProjects(data.projects)
        if (data.project) setProject(data.project)
        if (data.workspace) setWorkspace(data.workspace)
        if (data.workspaceFolders) setWorkspaceFolders(data.workspaceFolders)
        if (data.teamsByWorkspace) setTeamsByWorkspace(data.teamsByWorkspace)
        if (data.extraSessions) setExtraSessions(data.extraSessions)
        if (data.goalsByWorkspace) setGoalsByWorkspace(data.goalsByWorkspace)
        if (data.rulesByWorkspace) setRulesByWorkspace(data.rulesByWorkspace)
        if (data.skillsByWorkspace) setSkillsByWorkspace(data.skillsByWorkspace)
        if (data.kanbanByWorkspace) setKanbanByWorkspace(data.kanbanByWorkspace)
        if (data.servicesByWorkspace) setServicesByWorkspace(data.servicesByWorkspace)
        if (data.mcpByWorkspace) setMcpByWorkspace(data.mcpByWorkspace)
        if (data.threads) setThreads(data.threads)
        if (data.fileContents) setFileContents(data.fileContents)
        if (data.dirtyFiles) setDirtyFiles(data.dirtyFiles)
        if (data.approval) setApproval(data.approval)
        if (data.theme) setTheme(data.theme)
        if (data.language) setLanguage(data.language)
        if (typeof data.treeOpen === 'boolean') setTreeOpen(data.treeOpen)
        if (data.selectedFile !== undefined) setSelectedFile(data.selectedFile)
        if (data.openNodes) setOpenNodes(new Set(data.openNodes))
        if (data.tabs) setTabs(data.tabs)
        if (data.activeTabId) setActiveTabId(data.activeTabId)
        if (data.activeNav) setActiveNav(data.activeNav)
        if (data.activeSessionId !== undefined) setActiveSessionId(data.activeSessionId)
        if (data.rightTab) setRightTab(data.rightTab)
        if (typeof data.bottomOpen === 'boolean') setBottomOpen(data.bottomOpen)
        if (data.terminalTab) setTerminalTab(data.terminalTab)
        if (data.terminalLines) setTerminalLines(data.terminalLines)
        if (data.knowledgeTab) setKnowledgeTab(data.knowledgeTab)
        if (data.toolTab) setToolTab(data.toolTab)
      }
      setHydrated(true)
    })
    return () => { cancelled = true }
  }, [])

  useEffect(() => {
    try { localStorage.setItem('ds-theme', theme) } catch { /* prototype */ }
  }, [theme])

  useEffect(() => {
    try { localStorage.setItem('ds-language', language) } catch { /* prototype */ }
  }, [language])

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
      title: `@${sessionInfo(sessionId)?.name ?? sessionId}`,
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
    if (kind === 'focus') setActiveSessionId(focusSessionId)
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
    if (tab?.kind === 'focus') setActiveSessionId(focusSessionId)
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

  const openCreate = (kind: ModalKind, column = 'backlog') => {
    setForm({ title: '', description: '', content: '', column, role: 'Исполнитель', transport: 'stdio', idea: '', folder: '', team: kind === 'workspace' ? ['Аналитик', 'Исполнитель', 'Ревьювер'] : [], assignee: '' })
    setModal(kind)
  }

  const handleTreeAction = (action: TreeAction) => {
    openCreate(action)
  }

  const openAddMenu = (event: MouseEvent<HTMLButtonElement>) => {
    if (addMenuOpen) {
      setAddMenuOpen(false)
      return
    }
    const rect = event.currentTarget.getBoundingClientRect()
    setAddMenuPos({
      top: Math.max(16, Math.min(rect.top, window.innerHeight - 330)),
      left: rect.right + 10,
    })
    setAddMenuOpen(true)
  }

  const runAddAction = (action: TreeAction) => {
    setAddMenuOpen(false)
    openCreate(action)
  }

  const closeModal = () => {
    setModal(null)
    setForm({ title: '', description: '', content: '', column: 'backlog', role: 'Исполнитель', transport: 'stdio', idea: '', folder: '', team: [], assignee: '' })
    if (modal === 'analysis') {
      setProjectAnalysis(null)
      setSelectedProposals([])
    }
  }

  const saveFile = (path: string) => {
    setDirtyFiles((previous) => ({ ...previous, [path]: false }))
  }

  const createTeam = () => {
    if (teamMembers.length > 0) return
    const sessionId = workspace === 'Backend / Service1' ? 'orchestrator' : `orchestrator-${slug(workspace)}`
    setTeamsByWorkspace((previous) => ({
      ...previous,
      [workspace]: [{ role: 'Оркестратор', session: sessionId, status: 'idle' }],
    }))
    if (workspace !== 'Backend / Service1') {
      setExtraSessions((previous) => ({ ...previous, [sessionId]: { name: 'Оркестратор', role: 'orchestrator', status: 'idle' } }))
      setThreads((previous) => ({ ...previous, [sessionId]: [] }))
    }
    setActiveSessionId(sessionId)
  }

  const buildTeam = (workspaceName: string, roles: string[]) => {
    const stamp = Date.now()
    const members: TeamMember[] = []
    const sessions: Record<string, { name: string; role: string; status: string }> = {}
    const threads: Record<string, RichMessage[]> = {}
    roles.forEach((role, index) => {
      const sessionId = `bot-${slug(workspaceName)}-${stamp}-${index}`
      const status = role === 'Аналитик' ? 'active' : 'idle'
      members.push({ role, session: sessionId, status })
      sessions[sessionId] = { name: role, role: role.toLowerCase(), status }
      threads[sessionId] = []
    })
    return { members, sessions, threads }
  }

  const applyAnalysis = () => {
    if (!projectAnalysis) return
    const selected = projectAnalysis.proposals.filter((proposal) => selectedProposals.includes(proposal.id))
    if (selected.length === 0) return
    const additions = selected.map((proposal) => ({ proposal, team: buildTeam(proposal.name, proposal.team) }))
    setProjects((previous) => previous.map((item) => item.name === projectAnalysis.project
      ? { ...item, workspaces: [...new Set([...item.workspaces, ...selected.map((proposal) => proposal.name)])] }
      : item))
    setTeamsByWorkspace((previous) => ({
      ...previous,
      ...Object.fromEntries(additions.map(({ proposal, team }) => [proposal.name, team.members])),
    }))
    setExtraSessions((previous) => ({
      ...previous,
      ...Object.fromEntries(additions.flatMap(({ team }) => Object.entries(team.sessions))),
    }))
    setThreads((previous) => ({
      ...previous,
      ...Object.fromEntries(additions.flatMap(({ team }) => Object.entries(team.threads))),
    }))
    setWorkspaceFolders((previous) => ({
      ...previous,
      ...Object.fromEntries(selected.map((proposal) => [proposal.name, proposal.folder])),
    }))
    setProjectAnalysis(null)
    setSelectedProposals([])
    setModal(null)
    openScreen('team')
  }

  const selectProject = (nextProject: string) => {
    setProject(nextProject)
    switchWorkspace(projects.find((item) => item.name === nextProject)?.workspaces[0] ?? '')
  }

  const switchWorkspace = (next: string) => {
    const nextTeam = teamsByWorkspace[next] ?? []
    const nextTabs = tabs.filter((tab) => tab.kind !== 'editor' && tab.kind !== 'chat')
    const fallbackTabs = nextTabs.length > 0 ? nextTabs : [{ id: 'focus', kind: 'focus' as const, title: 'Фокус' }]
    setWorkspace(next)
    setSelectedFile('')
    setRightTab('team')
    setTabs(fallbackTabs)
    if (!nextTeam.some((member) => member.session === activeSessionId)) {
      setActiveSessionId(nextTeam.find((member) => member.session === 'executor')?.session ?? nextTeam[0]?.session ?? '')
    }
    if (!fallbackTabs.some((tab) => tab.id === activeTabId)) {
      const fallback = fallbackTabs.find((tab) => tab.kind === 'focus') ?? fallbackTabs[fallbackTabs.length - 1]
      setActiveTabId(fallback.id)
      if (fallback.kind === 'focus') setActiveSessionId(nextTeam[0]?.session ?? '')
      else if (fallback.sessionId) setActiveSessionId(fallback.sessionId)
    }
  }

  const toggleMcp = (id: string) => {
    setMcpServers((previous) => previous.map((server) => server.id === id ? {
      ...server,
      status: server.status === 'connected' ? 'disconnected' : 'connected',
    } : server))
  }

  const runTerminalCommand = () => {
    const command = terminalInput.trim()
    if (!command) return
    if (command === 'clear') {
      setTerminalLines([])
      setTerminalInput('')
      return
    }
    let output: string[] = []
    if (command === 'ls') output = ['src/', 'tests/', 'go.mod', 'handler.go', 'model.go']
    else if (command === 'git status') output = ['On branch task/ORD-123', 'Changes not staged for commit:', '  modified: backend/service1/src/handler.go']
    else if (command.startsWith('go test')) output = ['ok  github.com/ozon/service1/src  0.42s', 'PASS']
    else if (command.startsWith('go build')) output = ['✓ build succeeded']
    else if (command.startsWith('go run')) output = ['Starting server on :8080...']
    else if (command === 'pwd') output = ['/workspace/backend/service1']
    else if (command === 'age' || command === 'history') output = ['(демо-терминал: история недоступна)']
    else output = [`sh: ${command}: command not found`]
    setTerminalLines((previous) => [...previous, `$ ${command}`, ...output])
    setTerminalInput('')
  }

  const submitForm = () => {
    const title = form.title.trim()
    if (modal === 'project' && title) {
      const root = rootWorkspaceName(title)
      const directory = form.folder.trim() || `~/projects/${slug(title)}`
      const idea = form.idea.trim()
      const analystSessionId = `analyst-${slug(title)}-${Date.now()}`
      const proposals = idea ? analyzeIdea(idea, title, directory) : []
      const analystText = proposals.length > 0
        ? `Проект «${title}» создан. Я изучил идею: «${idea}».\n\nПредлагаю разбить проект на воркспейсы:\n${proposals.map((proposal) => `- ${proposal.name} — ${proposal.description}; команда: ${proposal.team.join(', ')}`).join('\n')}\n\nПапки и команды можно принять в предложении.`
        : `Проект «${title}» создан. Идея не задана — начну с уточнения требований и границ проекта.`
      const next: ProjectEntry = { name: title, workspaces: [root], description: form.description.trim(), idea, directory }
      setProjects((previous) => [...previous, next])
      setTeamsByWorkspace((previous) => ({
        ...previous,
        [root]: [{ role: 'Аналитик', session: analystSessionId, status: 'active' }],
      }))
      setExtraSessions((previous) => ({ ...previous, [analystSessionId]: { name: 'Аналитик', role: 'analyst', status: 'active' } }))
      setThreads((previous) => ({
        ...previous,
        [analystSessionId]: [{
          id: `analyst-message-${Date.now()}`,
          role: 'assistant',
          author: 'Аналитик',
          time: timeNow(),
          blocks: [{ kind: 'text', text: analystText }],
        }],
      }))
      setWorkspaceFolders((previous) => ({ ...previous, [root]: directory }))
      setProject(title)
      setWorkspace(root)
      setSelectedFile('')
      setRightTab('team')
      setTabs([{ id: 'focus', kind: 'focus', title: 'Фокус' }])
      setActiveTabId('focus')
      setActiveNav('focus')
      setActiveSessionId(analystSessionId)
      if (proposals.length > 0) {
        setProjectAnalysis({ project: title, idea, proposals })
        setSelectedProposals(proposals.map((proposal) => proposal.id))
        setModal('analysis')
      } else {
        closeModal()
      }
    } else if (modal === 'workspace' && title) {
      const name = title.split('/').map((part) => part.trim()).filter(Boolean).join(' / ') || title
      const folder = form.folder.trim() || `${projects.find((item) => item.name === project)?.directory ?? '~/projects'}/${slug(name)}`
      const team = buildTeam(name, form.team)
      setProjects((previous) => previous.map((item) => item.name === project && !item.workspaces.includes(name) ? { ...item, workspaces: [...item.workspaces, name] } : item))
      setWorkspaceFolders((previous) => ({ ...previous, [name]: folder }))
      setTeamsByWorkspace((previous) => ({ ...previous, [name]: team.members }))
      setExtraSessions((previous) => ({ ...previous, ...team.sessions }))
      setThreads((previous) => ({ ...previous, ...team.threads }))
      switchWorkspace(name)
      setActiveSessionId(team.members[0]?.session ?? '')
      closeModal()
    } else if (modal === 'bot' && title) {
      const role = form.role || 'Исполнитель'
      const sessionId = `bot-${Date.now()}`
      const member: TeamMember = { role, session: sessionId, status: 'idle' }
      setTeamsByWorkspace((previous) => ({ ...previous, [workspace]: [...(previous[workspace] ?? []), member] }))
      setExtraSessions((previous) => ({ ...previous, [sessionId]: { name: title, role, status: 'idle' } }))
      setThreads((previous) => ({ ...previous, [sessionId]: [] }))
      closeModal()
    } else if (modal === 'mcp' && title) {
      const transport = form.transport as McpTransport
      setMcpServers((previous) => [...previous, {
        id: `mcp-${Date.now()}`,
        name: title,
        transport,
        target: form.content.trim() || (transport === 'stdio' ? 'npx -y <mcp-server>' : 'https://mcp.local/sse'),
        status: 'connected',
        tools: [],
      }])
      closeModal()
      openScreen('mcp')
    } else if (modal === 'rule' && title) {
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
                  { id: `#K-${String(Date.now()).slice(-3)}`, title, lead: form.assignee || null, action: null },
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
    const name = sessionInfo(sessionId)?.name ?? 'Агент'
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
    mcp: 'mcp',
    stats: 'stats',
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
          <span>{tr(tab.title)}</span>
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
            <div className="v3-kicker">{tr('Редактор файла')}</div>
            <h1 className="v3-title">{file?.name ?? path.split('/').pop() ?? tr('Файл')}</h1>
            <div className="v3-subtitle">{path} · {dirtyFiles[path] ? 'есть несохранённые изменения' : 'сохранено'}</div>
          </div>
          <div className="v3-head-meta">
            <button type="button" className="v3-btn" onClick={() => setPreviewFile(path)}>{tr('Просмотр')}</button>
            <button type="button" className="v3-btn v3-btn-primary" onClick={() => saveFile(path)}>{tr('Сохранить')}</button>
          </div>
        </div>
        <section className="v3-card v3-editor-card">
          <div className="v3-card-head">
            <span>{tr('Редактор')}</span>
            <span className="v3-card-meta">{file?.language ?? 'text'} · {lines.length} строк</span>
          </div>
          <CodeEditor
            value={content}
            language={file?.language ?? 'text'}
            ariaLabel={`Редактор ${file?.name ?? path}`}
            onChange={(next) => {
              setFileContents((previous) => ({ ...previous, [path]: next }))
              setDirtyFiles((previous) => ({ ...previous, [path]: true }))
            }}
          />
        </section>
      </>
    )
  }

  const renderChat = () => (
    <>
      <div className="v3-main-head">
        <div>
          <div className="v3-kicker">{tr('Сессия')}</div>
          <h1 className="v3-title">{activeSession?.name ?? 'Чат'}</h1>
          <div className="v3-subtitle">@{activeSessionId} · {activeSession?.role ?? 'агент'}</div>
        </div>
        <div className="v3-head-meta">
          <button type="button" className="v3-btn" onClick={() => openScreen('focus')}>{tr('К фокусу задачи')}</button>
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
          <div className="v3-kicker">{tr('Команда')}</div>
          <h1 className="v3-title">{tr('Задачи')}</h1>
          <div className="v3-subtitle">{kanban.reduce((sum, column) => sum + column.cards.length, 0)} карточек на доске · {workspace}</div>
        </div>
        <div className="v3-head-meta">
          <label className="v3-task-team">
            <span>{tr('Команда')}</span>
            <select value={workspace} onChange={(event) => switchWorkspace(event.target.value)}>
              {workspaceOptions.map((option) => <option key={option}>{option}</option>)}
            </select>
          </label>
          <button type="button" className="v3-btn v3-btn-primary" onClick={() => openCreate('task')}>{tr('＋ Новая задача')}</button>
        </div>
      </div>
      <div className="v3-kanban">
        {kanban.map((column) => (
          <div className="v3-kanban-col" key={column.key}>
            <div className="v3-kanban-col-head">
              <span><i style={{ background: column.dot }} />{column.name}</span>
              <span className="v3-kanban-col-actions">
                <span>{column.cards.length}</span>
                <button type="button" title={`Добавить задачу в колонку «${column.name}»`} aria-label={`Добавить задачу в колонку «${column.name}»`} onClick={() => openCreate('task', column.key)}>＋</button>
              </span>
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
          <div className="v3-kicker">{tr('Команда')}</div>
          <h1 className="v3-title">{tr('Команда и цели')}</h1>
          <div className="v3-subtitle">Цели, роли и загрузка агентов · {workspace}</div>
        </div>
        <div className="v3-head-meta">
          <button type="button" className="v3-btn" onClick={() => openCreate('goal')}>{tr('＋ Новая цель')}</button>
          {teamMembers.length === 0
            ? <button type="button" className="v3-btn v3-btn-primary" onClick={createTeam}>{tr('Создать команду')}</button>
            : <button type="button" className="v3-btn v3-btn-primary" onClick={() => openCreate('bot')}>＋ {tr('Донайм')}</button>}
        </div>
      </div>
      <div className="v3-two-col">
        <section className="v3-card v3-list-card">
          <div className="v3-card-head"><span>Цели</span><span className="v3-card-meta">{goals.length}</span></div>
          <div className="v3-list-body">
            {goals.length === 0 && (
              <div className="v3-team-empty">
                <div>В этом воркспейсе целей пока нет.</div>
                <button type="button" className="v3-btn v3-btn-primary" onClick={() => openCreate('goal')}>{tr('＋ Новая цель')}</button>
              </div>
            )}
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
          <div className="v3-card-head"><span>Агенты</span><span className="v3-card-meta">{teamMembers.length} в команде</span></div>
          <div className="v3-list-body">
            {teamMembers.length === 0 && (
              <div className="v3-team-empty">
                <div>{tr('Команда для этого воркспейса ещё не создана.')}</div>
                <button type="button" className="v3-btn v3-btn-primary" onClick={createTeam}>{tr('Создать команду')}</button>
              </div>
            )}
            {teamMembers.map((member) => (
              <div className="v3-team-row" key={member.session} onClick={() => openChat(member.session)}>
                <div className={`v3-avatar v3-avatar-${member.session}`}>{(sessionInfo(member.session)?.name ?? member.role).slice(0, 1)}</div>
                <div className="v3-agent-copy">
                  <div className="v3-agent-name">{sessionInfo(member.session)?.name ?? member.role}</div>
                  <div className="v3-agent-status"><span className={`v3-status-dot ${member.status}`} />{STATUS_LABEL[member.status] ?? member.status}{extraSessions[member.session] && <span> · {extraSessions[member.session].role}</span>}</div>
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
            <div className="v3-kicker">{tr('Знания команды')}</div>
            <h1 className="v3-title">{tr('Правила и скиллы')}</h1>
            <div className="v3-subtitle">Файлы-источники: правила и навыки, которые используют агенты · {workspace}</div>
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
          <div className="v3-kicker">{tr('Дизайн')}</div>
          <h1 className="v3-title">{tr('Дизайн-концепты')}</h1>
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

  const renderMcp = () => (
    <>
      <div className="v3-main-head">
        <div>
          <div className="v3-kicker">{tr('Интеграции')}</div>
          <h1 className="v3-title">MCP</h1>
          <div className="v3-subtitle">Model Context Protocol · серверы и инструменты · {workspace}</div>
        </div>
        <div className="v3-head-meta">
          <button type="button" className="v3-btn v3-btn-primary" onClick={() => openCreate('mcp')}>{tr('＋ Подключить MCP')}</button>
        </div>
      </div>
      {mcpServers.length === 0 ? (
        <section className="v3-card">
          <div className="v3-team-empty">
            <div>В этом воркспейсе MCP-серверы ещё не подключены.</div>
            <button type="button" className="v3-btn v3-btn-primary" onClick={() => openCreate('mcp')}>{tr('＋ Подключить MCP')}</button>
          </div>
        </section>
      ) : (
        <div className="v3-mcp-grid">
          {mcpServers.map((server) => (
            <section className="v3-card v3-mcp-card" key={server.id}>
              <div className="v3-card-head">
                <span>{server.name}</span>
                <span className={`v3-mcp-status ${server.status}`}><span className="v3-status-dot" />{server.status === 'connected' ? 'подключён' : 'отключён'}</span>
              </div>
              <div className="v3-mcp-body">
                <div className="v3-mcp-line"><span>Транспорт</span><code>{server.transport}</code></div>
                <div className="v3-mcp-line"><span>Команда / URL</span><code className="v3-mcp-target">{server.target}</code></div>
                <div className="v3-mcp-tools">
                  {server.tools.length > 0 ? server.tools.map((tool) => <span key={tool}>{tool}</span>) : <span className="v3-mcp-empty">Инструменты появятся после рукопожатия</span>}
                </div>
                <button type="button" className="v3-btn" onClick={() => toggleMcp(server.id)}>
                  {server.status === 'connected' ? 'Отключить' : 'Подключить'}
                </button>
              </div>
            </section>
          ))}
        </div>
      )}
    </>
  )

  const renderTools = () => (
    <>
      <div className="v3-main-head">
        <div>
          <div className="v3-kicker">{tr('Рабочие инструменты')}</div>
          <h1 className="v3-title">{tr('Инструменты')}</h1>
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

  const renderStats = () => {
    const projectStats = projects.map((item) => {
      const workspaces = item.workspaces.map((name) => {
        const wsGoals = goalsByWorkspace[name] ?? []
        const wsTasks = (kanbanByWorkspace[name] ?? []).flatMap((column) => column.cards)
        const wsProgress = wsGoals.length > 0 ? Math.round(wsGoals.reduce((sum, goal) => sum + goal.progress, 0) / wsGoals.length) : null
        return {
          name,
          folder: workspaceFolders[name] ?? '—',
          team: teamsByWorkspace[name]?.length ?? 0,
          goals: wsGoals.length,
          tasks: wsTasks.length,
          mcp: (mcpByWorkspace[name] ?? []).filter((server) => server.status === 'connected').length,
          progress: wsProgress,
        }
      })
      const allGoals = item.workspaces.flatMap((name) => goalsByWorkspace[name] ?? [])
      return {
        name: item.name,
        description: item.description,
        workspaces,
        team: workspaces.reduce((sum, workspace) => sum + workspace.team, 0),
        goals: allGoals.length,
        tasks: workspaces.reduce((sum, workspace) => sum + workspace.tasks, 0),
        mcp: workspaces.reduce((sum, workspace) => sum + workspace.mcp, 0),
        progress: allGoals.length > 0 ? Math.round(allGoals.reduce((sum, goal) => sum + goal.progress, 0) / allGoals.length) : null,
      }
    })
    const current = projectStats.find((item) => item.name === project) ?? projectStats[0]
    return (
      <>
        <div className="v3-main-head">
          <div>
            <div className="v3-kicker">{tr('Проект')}</div>
            <h1 className="v3-title">{tr('Статистика')}</h1>
            <div className="v3-subtitle">Проект и подпроекты: команды, цели, задачи, MCP</div>
          </div>
        </div>
        <div className="v3-stats-grid">
          {projectStats.map((item) => (
            <button type="button" className={`v3-card v3-stat-card ${item.name === project ? 'active' : ''}`} key={item.name} onClick={() => selectProject(item.name)}>
              <div className="v3-stat-card-head"><strong>{item.name}</strong><span>{item.workspaces.length} {tr('Воркспейсов')}</span></div>
              {item.description && <div className="v3-stat-desc">{item.description}</div>}
              <div className="v3-stat-metrics">
                <span><small>{tr('Агентов')}</small><strong>{item.team}</strong></span>
                <span><small>{tr('Целей')}</small><strong>{item.goals}</strong></span>
                <span><small>{tr('Задач')}</small><strong>{item.tasks}</strong></span>
                <span><small>{tr('Подключённых MCP')}</small><strong>{item.mcp}</strong></span>
              </div>
              <div className="v3-stat-progress-row"><span>{tr('Средний прогресс целей')}</span><strong>{item.progress === null ? '—' : `${item.progress}%`}</strong></div>
              <div className="v3-stat-bar"><i style={{ width: `${item.progress ?? 0}%` }} /></div>
            </button>
          ))}
        </div>
        {current && (
          <section className="v3-card v3-stat-subprojects">
            <div className="v3-card-head"><span>{tr('Подпроекты')} · {current.name}</span><span className="v3-card-meta">{current.workspaces.length} {tr('Воркспейсов')}</span></div>
            {current.workspaces.length === 0 ? (
              <div className="v3-team-empty">{tr('Нет воркспейсов')}</div>
            ) : (
              <div className="v3-stat-workspace-list">
                {current.workspaces.map((workspace) => (
                  <button type="button" className="v3-stat-workspace" key={workspace.name} onClick={() => { switchWorkspace(workspace.name); openScreen('kanban') }}>
                    <span className="v3-stat-ws-name"><strong>{workspace.name}</strong><small>{workspace.folder}</small></span>
                    <span><small>{tr('Агентов')}</small><strong>{workspace.team}</strong></span>
                    <span><small>{tr('Целей')}</small><strong>{workspace.goals}</strong></span>
                    <span><small>{tr('Задач')}</small><strong>{workspace.tasks}</strong></span>
                    <span><small>MCP</small><strong>{workspace.mcp}</strong></span>
                    <span className="v3-stat-ws-progress"><small>{tr('Прогресс')}</small><strong>{workspace.progress === null ? '—' : `${workspace.progress}%`}</strong></span>
                  </button>
                ))}
              </div>
            )}
          </section>
        )}
      </>
    )
  }

  const renderTests = () => {
    const results = countTestResults(TEST_DATA)
    return (
      <>
        <div className="v3-main-head">
          <div>
            <div className="v3-kicker">{tr('Проверка')}</div>
            <h1 className="v3-title">{tr('Тесты')}</h1>
            <div className="v3-subtitle">Дерево пакетов и тестов · как в макете</div>
          </div>
          <div className="v3-head-meta">
            <button type="button" className="v3-btn v3-btn-primary" onClick={() => undefined}>{tr('▶ Запустить все')}</button>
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
          <div className="v3-kicker">{tr('Лента')}</div>
          <h1 className="v3-title">{tr('Активность')}</h1>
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
          <div className="v3-kicker">{tr('Настройки')}</div>
          <h1 className="v3-title">{tr('Настройки')}</h1>
          <div className="v3-subtitle">{tr('Параметры прототипа; изменения не сохраняются на сервер')}</div>
        </div>
      </div>
      <section className="v3-card v3-list-card">
        <div className="v3-list-body v3-settings-form">
          <label>
            {tr('Язык интерфейса')}
            <select value={language} onChange={(event) => setLanguage(event.target.value as 'ru' | 'en')}>
              <option value="ru">{tr('Русский')}</option>
              <option value="en">English</option>
            </select>
          </label>
          <label>
            {tr('Цветовая схема')}
            <select value={theme} onChange={(event) => setTheme(event.target.value as 'dark' | 'light')}>
              <option value="dark">{tr('Тёмная')}</option>
              <option value="light">{tr('Светлая')}</option>
            </select>
          </label>
          <div className="v3-setting-toggle"><span>{tr('Хранилище')}</span><span className="v3-storage-value">{storageBackend === 'file' ? 'JSON file (Tauri)' : storageBackend === 'browser' ? 'localStorage (JSON)' : storageBackend === 'loading' ? '…' : tr('Недоступно')}</span></div>
          <label>{tr('Модель по умолчанию')}<input defaultValue="local/ollama · qwen2.5-coder" /></label>
          <label>{tr('Лимит WIP')}<input defaultValue="3" /></label>
          <label>{tr('Бюджет, токенов в сутки')}<input defaultValue="100000" /></label>
          <label>{tr('Воркспейс по умолчанию')}<input defaultValue="Backend / Service1" /></label>
          <div className="v3-setting-toggle"><span>{tr('Требовать одобрение на merge')}</span><input type="checkbox" defaultChecked disabled /></div>
          <button type="button" className="v3-btn v3-btn-primary" onClick={() => setModal(null)}>{tr('Сохранить (демо)')}</button>
        </div>
      </section>
    </>
  )

  const paletteQuery = modal === 'palette' ? form.title.trim() : ''
  const paletteMode = paletteQuery.startsWith('>') ? 'commands' : paletteQuery.startsWith('#') ? 'text' : paletteQuery.startsWith('@') ? 'symbols' : 'default'
  const paletteTerm = paletteMode === 'default' ? paletteQuery.trim().toLowerCase() : paletteQuery.slice(1).trim().toLowerCase()
  const palettePath = activeTab?.file ?? selectedFile
  const paletteFile = FILES_DATA[palettePath]
  const paletteContent = fileContents[palettePath] ?? paletteFile?.content ?? ''
  const paletteTextResults: PaletteItem[] = paletteMode === 'text' && paletteTerm.length > 0
    ? Object.entries(fileContents).flatMap(([path, content]) => {
        const name = FILES_DATA[path]?.name ?? path.split('/').pop() ?? path
        return content.split('\n').flatMap((line, index): PaletteItem[] => {
          if (!line.toLowerCase().includes(paletteTerm)) return []
          return [{ label: `${name}:${index + 1} · ${line.trim().slice(0, 90)}`, hint: 'текст', run: () => openFile(path) }]
        })
      }).slice(0, 60)
    : []
  const paletteSymbolItems: PaletteItem[] = paletteMode === 'symbols'
    ? Array.from(paletteContent.matchAll(/^\s*(?:func(?:\s*\([^)]*\))?\s+([A-Za-z_]\w*)|function\s+([A-Za-z_]\w*)|class\s+([A-Za-z_]\w*)|type\s+([A-Za-z_]\w*))/gm))
        .map((match): PaletteItem => {
          const name = match[1] || match[2] || match[3] || match[4]
          return { label: `${name}`, hint: 'символ', run: () => openFile(palettePath) }
        })
        .filter((item) => item.label.toLowerCase().includes(paletteTerm))
        .slice(0, 30)
    : []

  const modalContextLabel = modal === 'goal' ? 'Цель для команды'
    : modal === 'rule' ? 'Правило для команды'
      : modal === 'skill' ? 'Скилл для команды'
        : modal === 'bot' ? 'Бот для команды'
          : modal === 'task' ? 'Задача для воркспейса'
            : 'MCP для воркспейса'
  const agentCount = `${teamMembers.length} ${language === 'en' ? 'agents' : teamMembers.length === 1 ? 'агент' : teamMembers.length >= 2 && teamMembers.length <= 4 ? 'агента' : 'агентов'}`

  const snapshot = useMemo<StoredState>(() => ({
    version: 1,
    projects, project, workspace, workspaceFolders, teamsByWorkspace, extraSessions,
    goalsByWorkspace, rulesByWorkspace, skillsByWorkspace, kanbanByWorkspace, servicesByWorkspace, mcpByWorkspace,
    threads, fileContents, dirtyFiles, approval, theme, language, treeOpen, selectedFile,
    openNodes: Array.from(openNodes), tabs, activeTabId, activeNav, activeSessionId, rightTab,
    bottomOpen, terminalTab, terminalLines, knowledgeTab, toolTab,
  }), [
    projects, project, workspace, workspaceFolders, teamsByWorkspace, extraSessions,
    goalsByWorkspace, rulesByWorkspace, skillsByWorkspace, kanbanByWorkspace, servicesByWorkspace, mcpByWorkspace,
    threads, fileContents, dirtyFiles, approval, theme, language, treeOpen, selectedFile,
    openNodes, tabs, activeTabId, activeNav, activeSessionId, rightTab,
    bottomOpen, terminalTab, terminalLines, knowledgeTab, toolTab,
  ])

  useEffect(() => {
    if (!hydrated) return
    const timer = window.setTimeout(() => {
      void saveStore(snapshot).then((backend) => {
        setStorageBackend((previous) => previous === backend ? previous : backend)
      })
    }, 300)
    return () => window.clearTimeout(timer)
  }, [hydrated, snapshot])

  return (
    <div className="v3-page" data-theme={theme}>
      <div className="v3-app">
        <header className="v3-topbar">
          <div className="v3-brand">
            <div className="v3-logo">DS</div>
            <div>
              <div className="v3-brand-name">DS Studio</div>
              <div className="v3-brand-sub">AI-native workspace</div>
            </div>
          </div>
          <label className="v3-search">
            <Icon name="search" size={16} />
            <input
              aria-label="Поиск"
              placeholder={tr('Поиск по проекту... (⌘K)')}
              readOnly
              onFocus={() => openCreate('palette')}
              onClick={() => openCreate('palette')}
            />
          </label>
          <div className="v3-top-right">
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
                <span>{tr(item.label)}</span>
              </button>
            ))}
            <button
              type="button"
              className="v3-nav-item v3-nav-add"
              aria-haspopup="menu"
              aria-expanded={addMenuOpen}
              onClick={openAddMenu}
            >
              <span className="v3-nav-icon"><Icon name="plus" size={19} /></span>
              <span>{tr('Добавить')}</span>
            </button>
            {addMenuOpen && addMenuPos && (
              <>
                <div className="v3-add-backdrop" onClick={() => setAddMenuOpen(false)} />
                <div className="v3-add-menu" role="menu" style={{ top: addMenuPos.top, left: addMenuPos.left }}>
                  <div className="v3-add-menu-title">{tr('Добавить')}</div>
                  <div className="v3-add-group-label">{tr('В воркспейс')}: <strong>{workspace}</strong></div>
                  {ADD_ACTIONS.filter((item) => item.scope === 'workspace').map((item) => (
                    <button type="button" key={item.action} role="menuitem" className="v3-add-item" onClick={() => runAddAction(item.action)}>
                      <span className="v3-add-item-icon"><Icon name={item.icon} size={14} /></span>
                      <span>{tr(item.label)}</span>
                    </button>
                  ))}
                  <div className="v3-add-group-label">{tr('В проект')}: <strong>{project}</strong></div>
                  {ADD_ACTIONS.filter((item) => item.scope === 'project').map((item) => (
                    <button type="button" key={item.action} role="menuitem" className="v3-add-item" onClick={() => runAddAction(item.action)}>
                      <span className="v3-add-item-icon"><Icon name={item.icon} size={14} /></span>
                      <span>{tr(item.label)}</span>
                    </button>
                  ))}
                </div>
              </>
            )}
          </nav>

          <aside className="v3-projects">
            <div className="v3-kicker">{tr('Проект')}</div>
            <select
              className="v3-project-title v3-project-select"
              aria-label={tr('Выбрать проект')}
              title={tr('Выбрать проект')}
              value={project}
              onChange={(event) => selectProject(event.target.value)}
            >
              {projectOptions.map((option) => <option key={option}>{option}</option>)}
            </select>
            <div className="v3-panel-sub">{tr('Рабочее пространство')}</div>
            <div className="v3-workspace-picker">
              <div className="v3-picker-label">{tr('Воркспейс и команда')}</div>
              <select
                className="v3-panel-workspace-select"
                aria-label={tr('Воркспейс и команда')}
                title={workspaceFolders[workspace] ? `Папка: ${workspaceFolders[workspace]}` : undefined}
                value={workspace}
                onChange={(event) => switchWorkspace(event.target.value)}
              >
                {workspaceOptions.map((option) => <option key={option}>{option}</option>)}
              </select>
              <div className="v3-picker-hint">{teamMembers.length > 0 ? `${tr('Команда')}: ${agentCount}` : tr('Команда не создана')}</div>
            </div>
            <div className="v3-project-actions">
              <button type="button" onClick={() => openCreate('workspace')}>＋ {tr('Воркспейс')}</button>
              <button type="button" onClick={() => openCreate('project')}>＋ {tr('Проект')}</button>
            </div>

            <div className="v3-tree-head">
              <div className="v3-section-label">{tr('Дерево проекта')}</div>
              <button
                type="button"
                className="v3-tree-toggle"
                title={tr(treeOpen ? 'Спрятать дерево' : 'Показать дерево')}
                onClick={() => setTreeOpen((value) => !value)}
              >
                {tr(treeOpen ? 'Спрятать' : 'Показать')}
              </button>
            </div>
            {treeOpen && (
              <div className="v3-tree" role="tree" aria-label={`Дерево проекта ${project}`}>
                <TreeRow
                  node={projectTree}
                  depth={0}
                  openNodes={openNodes}
                  activeSessionId={activeSessionId}
                  selectedFile={selectedFile}
                  activeWorkspaceId={activeWorkspaceId}
                  onToggle={toggleNode}
                  onSelectSession={openChat}
                  onOpenFile={openFile}
                  onOpenScreen={openScreen}
                  onAction={handleTreeAction}
                  activeWorkspace={workspace}
                  onSelectWorkspace={switchWorkspace}
                />
              </div>
            )}

            <div className="v3-project-foot">
              <div className="v3-foot-label">Правила и скиллы</div>
              <div className="v3-foot-value">{agentCount} · {workspaceOptions.length} воркспейсов</div>
            </div>
          </aside>

          <main className="v3-main">
            {renderTabs()}
            {activeKind === 'focus' ? (
              <>
            <div className="v3-main-head">
              <div>
                <div className="v3-kicker">{tr('Фокус задачи')}</div>
                <h1 className="v3-title">{hasFocusTask ? 'ORD-123 · Реализовать endpoint POST /orders' : tr('Нет активной задачи')}</h1>
                <div className="v3-subtitle">
                  {hasFocusTask
                    ? `Одна задача, один агент, одно решение. Критерии: ${done} из ${CHECKLIST.length}.`
                    : `Воркспейс ${workspace} · задач в работе нет`}
                </div>
              </div>
              {hasFocusTask && (
                <div className="v3-head-meta">
                  <span className="v3-pill v3-pill-active">В работе</span>
                  <span className="v3-pill">task/ORD-123</span>
                </div>
              )}
            </div>

            {activeSession ? (
              <RichChat
                sessionName={activeSession.name}
                sessionRole={activeSession.role}
                messages={threads[activeSessionId] ?? []}
                busy={Boolean(busySessions[activeSessionId])}
                compact
                onSend={(value, attachments) => sendRich(activeSessionId, value, attachments)}
                onStop={() => stopRich(activeSessionId)}
              />
            ) : (
              <section className="v3-card">
                <div className="v3-team-empty">
                  <div>В этом воркспейсе пока нет активной сессии.</div>
                  <button type="button" className="v3-btn v3-btn-primary" onClick={createTeam}>{tr('Создать команду')}</button>
                </div>
              </section>
            )}

            {hasFocusTask && <section className="v3-card v3-diff-card">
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
            </section>}

            {hasFocusTask && <div className="v3-checks">
              {CHECKLIST.map((item) => (
                <div key={item.text} className={`v3-check ${item.done ? 'done' : ''}`}>
                  <span>{item.done ? '✓' : '○'}</span>
                  {item.text}
                </div>
              ))}
            </div>}
              </>
            ) : activeKind === 'editor' ? renderEditor() : activeKind === 'chat' ? renderChat() : activeKind === 'kanban' ? renderKanban() : activeKind === 'team' ? renderTeam() : activeKind === 'rules' ? renderKnowledge() : activeKind === 'design' ? renderDesign() : activeKind === 'tools' ? renderTools() : activeKind === 'mcp' ? renderMcp() : activeKind === 'stats' ? renderStats() : activeKind === 'tests' ? renderTests() : activeKind === 'activity' ? renderActivity() : renderSettings()}
          </main>

          <aside className="v3-team">
            <div className="v3-right-tabs" role="tablist" aria-label="Правая панель">
              {([
                ['team', 'Команда'],
                ['git', 'Git'],
                ['tracker', 'Трекер'],
                ['db', 'БД'],
                ['plugins', 'Плагины'],
              ] as const).map(([id, label]) => (
                <button
                  key={id}
                  type="button"
                  role="tab"
                  aria-selected={rightTab === id}
                  className={`v3-right-tab ${rightTab === id ? 'active' : ''}`}
                  onClick={() => setRightTab(id)}
                >
                  {tr(label)}
                </button>
              ))}
            </div>

            {rightTab === 'team' && (
              <>
                <div className="v3-goal-card">
                  <GoalRing value={primaryGoal?.progress ?? 0} />
                  <div>
                    <div className="v3-kicker">{tr(primaryGoal ? 'Цель' : 'Цель не задана')}</div>
                    <div className="v3-goal-name">{primaryGoal?.name ?? tr('Нет активной цели')}</div>
                    <div className="v3-panel-sub">{primaryGoal ? `${primaryGoal.progress}% · ${agentCount}` : tr('Создайте цель в «Команде»')}</div>
                  </div>
                </div>

                <div className="v3-right-section-head">
                  <div className="v3-team-label">{tr('Команда').toUpperCase()}</div>
                  {teamMembers.length > 0 && (
                    <button type="button" className="v3-side-action" onClick={() => openCreate('bot')}>＋ {tr('Донайм')}</button>
                  )}
                </div>
                {teamMembers.length === 0 ? (
                  <div className="v3-side-empty">
                    <div>{tr('Команда для этого воркспейса ещё не создана.')}</div>
                    <button type="button" className="v3-btn v3-btn-primary" onClick={createTeam}>{tr('Создать команду')}</button>
                  </div>
                ) : (
                  <div className="v3-agent-list">
                    {teamMembers.map((member) => (
                      <div className="v3-agent" key={member.session} onClick={() => openChat(member.session)}>
                        <div className={`v3-avatar v3-avatar-${member.session}`}>{(sessionInfo(member.session)?.name ?? member.role).slice(0, 1)}</div>
                        <div className="v3-agent-copy">
                          <div className="v3-agent-name">{sessionInfo(member.session)?.name ?? member.role}</div>
                          <div className="v3-agent-status">
                            <span className={`v3-status-dot ${member.status}`} />
                            {STATUS_LABEL[member.status] ?? member.status}
                            {extraSessions[member.session] && <span> · {extraSessions[member.session].role}</span>}
                          </div>
                        </div>
                        <span className="v3-agent-chevron">›</span>
                      </div>
                    ))}
                  </div>
                )}

                {workspace === 'Backend / Service1' ? (
                <div className="v3-approval-card">
                  <div className="v3-approval-eyebrow">
                    <span className="v3-approval-bullet" />
                    {tr('Нужно ваше решение')}
                  </div>
                  <div className="v3-approval-title">{tr('Слияние task/ORD-123 в main')}</div>
                  <div className="v3-approval-copy">
                    {tr('Агент подготовил изменения. Merge и push выполняет только человек.')}
                  </div>
                  {approval === 'pending' ? (
                    <div className="v3-approval-actions">
                      <button type="button" className="v3-approve" onClick={() => setApproval('approved')}>
                        {tr('Одобрить')}
                      </button>
                      <button type="button" className="v3-reject" onClick={() => setApproval('rejected')}>
                        {tr('Отклонить')}
                      </button>
                    </div>
                  ) : (
                    <div className={`v3-approval-result ${approval}`}>
                      {approval === 'approved' ? 'Одобрено (демо)' : 'Отклонено (демо)'}
                    </div>
                  )}
                  <div className="v3-approval-hint">{tr('Прототип: действие не отправляется на сервер.')}</div>
                </div>
                ) : (
                  <div className="v3-side-empty">{tr('Для этого воркспейса нет ожидающих решений.')}</div>
                )}
              </>
            )}

            {rightTab === 'git' && (
              <>
                <div className="v3-side-title">Git</div>
                <div className="v3-side-meta">Ветка {GIT_DATA.branch} · ↑{GIT_DATA.ahead} ↓{GIT_DATA.behind}</div>
                <div className="v3-side-list">
                  {GIT_DATA.files.map((file) => (
                    <button type="button" className="v3-side-row" key={file.path} onClick={() => openFile(file.path)}>
                      <span className={`v3-git-status ${file.status}`}>{file.status}</span>
                      <span className="v3-side-row-text">{file.path}</span>
                    </button>
                  ))}
                </div>
                <div className="v3-side-title v3-side-title-small">Действия</div>
                <div className="v3-side-actions">
                  <button type="button" className="v3-btn">Commit staged</button>
                  <button type="button" className="v3-btn">Push</button>
                  <button type="button" className="v3-btn">Fetch</button>
                </div>
                <div className="v3-side-note">Commit / Push / Merge — только через подтверждение человека.</div>
              </>
            )}

            {rightTab === 'tracker' && (
              <>
                <div className="v3-side-title">Внешний трекер</div>
                <div className="v3-side-meta">Jira / YouTrack · ozon.atlassian.net</div>
                <div className="v3-side-list">
                  {ISSUES_DATA.map((issue) => (
                    <div className="v3-side-row v3-side-row-col" key={issue.key}>
                      <div><strong>{issue.key}</strong> <span className="v3-side-dim">{issue.status}</span></div>
                      <div>{issue.title}</div>
                      <div className="v3-side-dim">{issue.assignee} · {issue.priority}</div>
                    </div>
                  ))}
                </div>
                <div className="v3-side-note">Последняя синхронизация: 2 мин назад · демо.</div>
              </>
            )}

            {rightTab === 'db' && (
              <>
                <div className="v3-side-title">Подключения к БД</div>
                <div className="v3-side-list">
                  {DB_DATA.map((db) => (
                    <div className="v3-side-row" key={db.name}>
                      <span className={`v3-status-dot ${db.status === 'running' ? 'running' : 'idle'}`} />
                      <span>{db.name}</span>
                      <span className="v3-side-dim">{db.access}</span>
                    </div>
                  ))}
                </div>
                <div className="v3-side-list">
                  <div className="v3-side-row"><span className="v3-side-dim">▶ Новый запрос</span></div>
                  <div className="v3-side-row"><span className="v3-side-dim">📋 История запросов</span></div>
                </div>
              </>
            )}

            {rightTab === 'plugins' && (
              <>
                <div className="v3-side-title">Плагины</div>
                <div className="v3-side-list">
                  {PLUGIN_DATA.map((plugin) => (
                    <div className="v3-side-row" key={plugin.name}>
                      <span>{plugin.name}</span>
                      <span className="v3-side-dim">{plugin.status}</span>
                    </div>
                  ))}
                </div>
                <div className="v3-side-note">dsh-kanban · dsh-memory · git-integration · tracker-sync · db-explorer</div>
              </>
            )}
          </aside>
        </div>

        <section className={`v3-terminal ${bottomOpen ? 'open' : ''}`} aria-label="Нижняя панель">
          <div className="v3-terminal-bar">
            {([
              ['terminal', 'Терминал'],
              ['problems', 'Проблемы'],
              ['output', 'Вывод'],
            ] as const).map(([id, label]) => (
              <button
                key={id}
                type="button"
                className={`v3-terminal-tab ${terminalTab === id ? 'active' : ''}`}
                onClick={() => { setTerminalTab(id); setBottomOpen(true) }}
              >
                {label}
                {id === 'problems' && <span className="v3-terminal-badge">2</span>}
              </button>
            ))}
            <span className="v3-terminal-cwd">{workspace}</span>
            <button type="button" className="v3-terminal-toggle" title={bottomOpen ? 'Свернуть' : 'Развернуть'} onClick={() => setBottomOpen((value) => !value)}>
              {bottomOpen ? '▾' : '▸'}
            </button>
          </div>
          {bottomOpen && terminalTab === 'terminal' && (
            <div className="v3-terminal-body">
              <div className="v3-terminal-lines">
                {terminalLines.map((line, index) => <div className={`v3-terminal-line ${line.startsWith('$') ? 'cmd' : ''}`} key={index}>{line}</div>)}
              </div>
              <div className="v3-terminal-input-row">
                <span className="v3-terminal-prompt">$</span>
                <input
                  value={terminalInput}
                  onChange={(event) => setTerminalInput(event.target.value)}
                  onKeyDown={(event) => { if (event.key === 'Enter') runTerminalCommand() }}
                  placeholder="ls · git status · go test ./... · clear"
                  aria-label="Команда в терминале"
                />
              </div>
            </div>
          )}
          {bottomOpen && terminalTab === 'problems' && (
            <div className="v3-terminal-body v3-terminal-static">
              <div className="v3-problem-line"><span className="v3-problem-sev error">error</span><span>handler.go:19</span><span>необработанная ошибка err (go vet: unhandled error)</span></div>
              <div className="v3-problem-line"><span className="v3-problem-sev warn">warning</span><span>handler.go:20</span><span>TODO: добавить валидацию</span></div>
            </div>
          )}
          {bottomOpen && terminalTab === 'output' && (
            <div className="v3-terminal-body v3-terminal-static">
              <div className="v3-terminal-line">[LSP] gopls: connected, 2 projects</div>
              <div className="v3-terminal-line">[LLM] local/ollama: qwen2.5-coder:14b loaded</div>
              <div className="v3-terminal-line">[SSE] connected to dsh-server:7822</div>
              <div className="v3-terminal-line">[Memory] 1247 записей, 38 shared, 12 normative</div>
            </div>
          )}
        </section>
      </div>


      {modal && (
        <div className="v3-modal-backdrop" onClick={closeModal}>
          <div
            className={`v3-modal ${modal === 'palette' ? 'v3-palette-modal' : ''}`}
            role="dialog"
            aria-modal="true"
            onClick={(event) => event.stopPropagation()}
          >
            {modal === 'analysis' && projectAnalysis ? (
              <>
                <div className="v3-modal-head">
                  <div>
                    <div className="v3-kicker">{tr('Аналитик')}</div>
                    <div className="v3-modal-title">Разбить проект на воркспейсы?</div>
                  </div>
                  <button type="button" className="v3-modal-close" onClick={closeModal} aria-label="Закрыть">×</button>
                </div>
                <div className="v3-modal-body">
                  <div className="v3-analysis-quote">Идея: «{projectAnalysis.idea}»</div>
                  <div className="v3-analysis-copy">
                    Рутовый воркспейс и аналитик уже созданы. Аналитик изучил идею и предлагает разбить её на отдельные воркспейсы с командами. Можно снять лишние.
                  </div>
                  <div className="v3-analysis-list">
                    {projectAnalysis.proposals.map((proposal) => {
                      const checked = selectedProposals.includes(proposal.id)
                      return (
                        <label className={`v3-analysis-card ${checked ? 'checked' : ''}`} key={proposal.id}>
                          <input
                            type="checkbox"
                            checked={checked}
                            onChange={() => setSelectedProposals((previous) => checked ? previous.filter((id) => id !== proposal.id) : [...previous, proposal.id])}
                          />
                          <span className="v3-analysis-card-body">
                            <span className="v3-analysis-card-head"><strong>{proposal.name}</strong><code>{proposal.folder}</code></span>
                            <span className="v3-analysis-desc">{proposal.description}</span>
                            <span className="v3-analysis-team">Команда: {proposal.team.join(', ')}</span>
                          </span>
                        </label>
                      )
                    })}
                  </div>
                </div>
                <div className="v3-modal-actions">
                  <button type="button" className="v3-btn" onClick={closeModal}>Позже</button>
                  <button type="button" className="v3-btn v3-btn-primary" disabled={selectedProposals.length === 0} onClick={applyAnalysis}>
                    Добавить выбранные
                  </button>
                </div>
              </>
            ) : modal === 'palette' ? (
              <>
                <div className="v3-modal-head">
                  <div>
                    <div className="v3-kicker">{tr('Проект, команды, файлы и действия')}</div>
                    <div className="v3-modal-title">{tr('Поиск')}</div>
                  </div>
                  <button type="button" className="v3-modal-close" onClick={closeModal} aria-label="Закрыть">×</button>
                </div>
                <div className="v3-palette-search">
                  <Icon name="search" size={15} />
                  <input
                    autoFocus
                    value={form.title}
                    onChange={(event) => setForm((previous) => ({ ...previous, title: event.target.value }))}
                    placeholder={tr('Файл, проект... или > действия, # текст, @ символы')}
                  />
                </div>
                <div className="v3-palette-hints">
                  <button type="button" onClick={() => { setForm((previous) => ({ ...previous, title: '> ' })); requestAnimationFrame(() => (document.querySelector('.v3-palette-search input') as HTMLInputElement | null)?.focus()) }}>&gt; действия</button>
                  <button type="button" onClick={() => { setForm((previous) => ({ ...previous, title: '# ' })); requestAnimationFrame(() => (document.querySelector('.v3-palette-search input') as HTMLInputElement | null)?.focus()) }}># текст в файлах</button>
                  <button type="button" onClick={() => { setForm((previous) => ({ ...previous, title: '@ ' })); requestAnimationFrame(() => (document.querySelector('.v3-palette-search input') as HTMLInputElement | null)?.focus()) }}>@ символы</button>
                </div>
                {paletteMode === 'text' || paletteMode === 'symbols' ? (
                  <div className="v3-palette-list">
                    {(paletteMode === 'text' ? paletteTextResults : paletteSymbolItems).length === 0 ? (
                      <div className="v3-palette-empty">{tr('Ничего не найдено')}</div>
                    ) : (paletteMode === 'text' ? paletteTextResults : paletteSymbolItems).map((item, index) => (
                      <button type="button" key={`${item.label}-${index}`} className="v3-palette-row" onClick={() => { closeModal(); item.run() }}>
                        <span>{item.label}</span>
                        <span className="v3-palette-hint">{tr(item.hint)}</span>
                      </button>
                    ))}
                  </div>
                ) : (
                <div className="v3-palette-list">
                  {[
                    { label: 'Фокус задачи', hint: 'экран', run: () => openScreen('focus') },
                    { label: 'Задачи / канбан', hint: 'экран', run: () => openScreen('kanban') },
                    { label: 'Команда и цели', hint: 'экран', run: () => openScreen('team') },
                    { label: 'Правила и скиллы', hint: 'экран', run: () => openScreen('rules') },
                    { label: 'Дизайн', hint: 'экран', run: () => openScreen('design') },
                    { label: 'Инструменты', hint: 'экран', run: () => openScreen('tools') },
                    { label: 'Статистика', hint: 'экран', run: () => openScreen('stats') },
                    { label: 'Лента активности', hint: 'экран', run: () => openScreen('activity') },
                    { label: 'Настройки', hint: 'экран', run: () => openScreen('settings') },
                    ...projects.map((item) => ({
                      label: `Проект · ${item.name}`,
                      hint: 'проект',
                      run: () => selectProject(item.name),
                    })),
                    ...workspaceOptions.map((name) => ({
                      label: `Воркспейс · ${name}`,
                      hint: 'воркспейс',
                      run: () => switchWorkspace(name),
                    })),
                    ...workspaceOptions.map((name) => ({
                      label: `Команда · ${name}`,
                      hint: 'команда',
                      run: () => { switchWorkspace(name); openScreen('team') },
                    })),
                    ...teamMembers.map((member) => ({
                      label: sessionInfo(member.session)?.name ?? member.role,
                      hint: 'агент',
                      run: () => openChat(member.session),
                    })),
                    { label: 'Новая задача', hint: 'действие', run: () => openCreate('task') },
                    { label: 'Новая цель', hint: 'действие', run: () => openCreate('goal') },
                    { label: 'Новое правило', hint: 'действие', run: () => openCreate('rule') },
                    { label: 'Новый скилл', hint: 'действие', run: () => openCreate('skill') },
                    { label: 'Новый проект', hint: 'действие', run: () => openCreate('project') },
                    { label: 'Новый воркспейс', hint: 'действие', run: () => openCreate('workspace') },
                    { label: 'Донайм бота', hint: 'действие', run: () => openCreate('bot') },
                    { label: 'Подключить MCP', hint: 'действие', run: () => openCreate('mcp') },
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
                    .filter((item) => {
                      if (!`${item.label} ${item.hint}`.toLowerCase().includes(paletteTerm)) return false
                      if (paletteMode === 'commands') return item.hint === 'действие' || item.hint === 'экран'
                      return item.hint !== 'действие'
                    })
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
                )}
                <div className="v3-palette-foot">
                  {paletteMode === 'commands' ? tr('Режим действий: введите название команды.')
                    : paletteMode === 'text' ? tr('Поиск по тексту файлов.')
                      : paletteMode === 'symbols' ? tr('Символы текущего файла.')
                        : tr('> — действия, # — текст в файлах, @ — символы. Команда — это агенты воркспейса.')}
                </div>
              </>
            ) : (
              <>
                <div className="v3-modal-head">
                  <div>
                    <div className="v3-kicker">
                      {modal === 'rule' ? 'Правило' : modal === 'skill' ? 'Скилл' : modal === 'goal' ? 'Цель' : modal === 'task' ? 'Задача' : modal === 'project' ? 'Проект' : modal === 'workspace' ? 'Воркспейс' : modal === 'mcp' ? 'MCP' : 'Бот'}
                    </div>
                    <div className="v3-modal-title">
                      {modal === 'rule' ? 'Новое правило' : modal === 'skill' ? 'Новый скилл' : modal === 'goal' ? 'Новая цель' : modal === 'task' ? 'Новая задача' : modal === 'project' ? 'Новый проект' : modal === 'workspace' ? 'Новый воркспейс' : modal === 'mcp' ? 'Подключить MCP' : 'Нанять бота'}
                    </div>
                  </div>
                  <button type="button" className="v3-modal-close" onClick={closeModal} aria-label="Закрыть">×</button>
                </div>
                <div className="v3-modal-body">
                  {(modal === 'goal' || modal === 'rule' || modal === 'skill' || modal === 'bot' || modal === 'task' || modal === 'mcp') && (
                    <div className="v3-modal-context">
                      <div className="v3-modal-context-main">
                        {tr(modalContextLabel)}:
                        <select className="v3-inline-select" aria-label={tr('Воркспейс и команда')} value={workspace} onChange={(event) => switchWorkspace(event.target.value)}>
                          {workspaceOptions.map((option) => <option key={option}>{option}</option>)}
                        </select>
                      </div>
                      <div className="v3-modal-context-sub">
                        {tr('Проект')}:
                        <select className="v3-inline-select" aria-label={tr('Выбрать проект')} value={project} onChange={(event) => selectProject(event.target.value)}>
                          {projectOptions.map((option) => <option key={option}>{option}</option>)}
                        </select>
                        <span>· {tr('Команда')}: {teamMembers.length > 0 ? agentCount : tr('не создана')}</span>
                      </div>
                    </div>
                  )}
                  <label className="v3-field">
                    {tr('Название')}
                    <input
                      autoFocus
                      value={form.title}
                      onChange={(event) => setForm((previous) => ({ ...previous, title: event.target.value }))}
                      placeholder={modal === 'goal' ? 'Например, Order API v2' : modal === 'task' ? 'Что нужно сделать' : modal === 'project' ? 'Например, Маркетплейс' : modal === 'workspace' ? 'Например, Backend / Payments' : modal === 'bot' ? 'Имя бота' : modal === 'mcp' ? 'Имя сервера' : 'Название'}
                    />
                  </label>
                  {modal === 'mcp' ? (
                    <>
                      <label className="v3-field">
                        {tr('Транспорт')}
                        <select value={form.transport} onChange={(event) => setForm((previous) => ({ ...previous, transport: event.target.value }))}>
                          <option value="stdio">stdio</option>
                          <option value="sse">sse</option>
                          <option value="http">http</option>
                        </select>
                      </label>
                      <label className="v3-field">
                        {tr('Команда или URL')}
                        <input
                          value={form.content}
                          onChange={(event) => setForm((previous) => ({ ...previous, content: event.target.value }))}
                          placeholder="npx -y @modelcontextprotocol/server-filesystem ."
                        />
                      </label>
                    </>
                  ) : modal === 'project' ? (
                    <>
                      <label className="v3-field">
                        {tr('Описание')}
                        <input
                          value={form.description}
                          onChange={(event) => setForm((previous) => ({ ...previous, description: event.target.value }))}
                          placeholder="Коротко о проекте"
                        />
                      </label>
                      <label className="v3-field">
                        {tr('Идея')}
                        <textarea
                          rows={4}
                          value={form.idea}
                          onChange={(event) => setForm((previous) => ({ ...previous, idea: event.target.value }))}
                          placeholder="Например: маркетплейс с заказами, оплатой и доставкой"
                        />
                      </label>
                      <label className="v3-field">
                        {tr('Каталог на диске')}
                        <span className="v3-folder-row">
                          <input
                            value={form.folder}
                            onChange={(event) => setForm((previous) => ({ ...previous, folder: event.target.value }))}
                            placeholder={`~/projects/${slug(form.title || 'project')}`}
                          />
                          <button type="button" className="v3-btn" onClick={() => folderInputRef.current?.click()}>{tr('Выбрать папку')}</button>
                        </span>
                      </label>
                      <div className="v3-form-hint">Создастся рутовый воркспейс Root / {form.title || 'Проект'} с одним аналитиком. Если идея заполнена, он сразу предложит разбиение на воркспейсы с командами.</div>
                    </>
                  ) : modal === 'workspace' ? (
                    <>
                      <label className="v3-field">
                        {tr('Папка на диске')}
                        <span className="v3-folder-row">
                          <input
                            value={form.folder}
                            onChange={(event) => setForm((previous) => ({ ...previous, folder: event.target.value }))}
                            placeholder="~/projects/…"
                          />
                          <button type="button" className="v3-btn" onClick={() => folderInputRef.current?.click()}>{tr('Выбрать папку')}</button>
                        </span>
                      </label>
                      <label className="v3-field">
                        {tr('Команда')}
                        <span className="v3-team-picker">
                          {TEAM_ROLES.map((role) => {
                            const checked = form.team.includes(role)
                            return (
                              <label className={`v3-team-option ${checked ? 'checked' : ''}`} key={role}>
                                <input
                                  type="checkbox"
                                  checked={checked}
                                  onChange={() => setForm((previous) => ({ ...previous, team: checked ? previous.team.filter((item) => item !== role) : [...previous.team, role] }))}
                                />
                                {role}
                              </label>
                            )
                          })}
                        </span>
                      </label>
                      <div className="v3-form-hint">Каждая выбранная роль станет отдельным ботом в команде нового воркспейса.</div>
                    </>
                  ) : modal === 'bot' ? (
                    <label className="v3-field">
                      Роль
                      <select value={form.role} onChange={(event) => setForm((previous) => ({ ...previous, role: event.target.value }))}>
                        {TEAM_ROLES.map((role) => <option key={role} value={role}>{role}</option>)}
                      </select>
                    </label>
                  ) : modal === 'task' ? (
                    <>
                      <label className="v3-field">
                        {tr('Колонка')}
                        <select value={form.column} onChange={(event) => setForm((previous) => ({ ...previous, column: event.target.value }))}>
                          {kanban.map((column) => <option key={column.key} value={column.key}>{column.name}</option>)}
                        </select>
                      </label>
                      <label className="v3-field">
                        {tr('Исполнитель')}
                        <select value={form.assignee} onChange={(event) => setForm((previous) => ({ ...previous, assignee: event.target.value }))}>
                          <option value="">{tr('Не назначен')}</option>
                          {teamMembers.map((member) => (
                            <option key={member.session} value={sessionInfo(member.session)?.name ?? member.role}>{sessionInfo(member.session)?.name ?? member.role}</option>
                          ))}
                        </select>
                      </label>
                    </>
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
                  <button type="button" className="v3-btn" onClick={closeModal}>{tr('Отмена')}</button>
                  <button type="button" className="v3-btn v3-btn-primary" disabled={!form.title.trim()} onClick={submitForm}>
                    {tr(modal === 'mcp' ? 'Подключить' : 'Создать')}
                  </button>
                </div>
              </>
            )}
            {modal !== 'palette' && modal !== 'analysis' && (
              <input
                ref={(node) => {
                  folderInputRef.current = node
                  if (node) {
                    node.setAttribute('webkitdirectory', '')
                    node.setAttribute('directory', '')
                  }
                }}
                type="file"
                multiple
                hidden
                onChange={(event) => {
                  const file = event.target.files?.[0]
                  if (file?.webkitRelativePath) {
                    setForm((previous) => ({ ...previous, folder: file.webkitRelativePath.split('/')[0] }))
                  }
                  event.target.value = ''
                }}
              />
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
