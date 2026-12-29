import { GOALS, TEAM, TEST_TREE } from '../data/mock'
import type { Activity, Service, SessionsMap } from '../types'
import { TestTree, type TestNode } from './TestTree'

interface Props {
  activeActivity: Activity
  sessions: SessionsMap
  services: Service[]
  onOpenFile: (path: string) => void
  onOpenChat: (sessionId: string) => void
  onOpenKanban: () => void
  onToggleService: (index: number) => void
}

const TEST_TREE_DATA = TEST_TREE as unknown as TestNode[]
const GOALS_DATA = GOALS as unknown as { id: string; name: string; progress: number; status: string; meta: string }[]
const TEAM_DATA = TEAM as unknown as { role: string; session: string; status: string }[]

function goalIcon(status: string): string {
  if (status === 'done') return '✅'
  if (status === 'active') return '🎯'
  return '⛔'
}

function goalClass(status: string): string {
  if (status === 'done') return 'goal-done'
  if (status === 'active') return 'goal-active'
  return 'goal-blocked'
}

function goalDot(status: string): string {
  if (status === 'done') return 'passed'
  if (status === 'active') return 'active'
  return 'failed'
}

export function Sidebar({
  activeActivity,
  sessions,
  services,
  onOpenFile,
  onOpenChat,
  onOpenKanban,
  onToggleService,
}: Props) {
  const sessionName = (id: string, fallback: string) => sessions[id]?.name ?? fallback
  const sessionStatus = (id: string, fallback = 'idle') => sessions[id]?.status ?? fallback

  const fileNode = (path: string, name: string, padding: number) => (
    <div
      className={`tree-node file ${path.endsWith('handler.go') ? 'active' : ''}`}
      style={{ paddingLeft: padding }}
      onClick={() => onOpenFile(path)}
    >
      <span className="icon">📄</span>
      <span className="name">{name}</span>
    </div>
  )

  const sessionNode = (id: string, name: string, padding: number) => (
    <div className="tree-node session" style={{ paddingLeft: padding }} onClick={() => onOpenChat(id)}>
      <span className="icon">🧠</span>
      <span className="name">{name}</span>
      <span className={`status-dot dot-${sessionStatus(id)}`} />
    </div>
  )

  const tree = (
    <>
      <div className="tree-node" style={{ paddingLeft: 8 }}><span className="caret">▾</span><span className="icon">📦</span><span className="name">ОЗОН</span></div>
      {sessionNode('analyst', sessionName('analyst', 'Аналитик'), 24)}
      {sessionNode('manager', sessionName('manager', 'Менеджер'), 24)}
      <div className="tree-node" style={{ paddingLeft: 24 }}><span className="caret">▾</span><span className="icon">📁</span><span className="name">Backend</span></div>
      <div className="tree-node" style={{ paddingLeft: 40 }}><span className="caret">▾</span><span className="icon">📁</span><span className="name">Service1</span></div>
      <div className="tree-node kanban" style={{ paddingLeft: 56 }} onClick={onOpenKanban}><span className="icon">📋</span><span className="name">Kanban</span><span className="badge">4</span></div>
      <div className="tree-node folder" style={{ paddingLeft: 56 }}><span className="caret">▾</span><span className="icon">📁</span><span className="name">src</span></div>
      {fileNode('backend/service1/src/main.go', 'main.go', 72)}
      {fileNode('backend/service1/src/handler.go', 'handler.go', 72)}
      {fileNode('backend/service1/src/model.go', 'model.go', 72)}
      {fileNode('backend/service1/go.mod', 'go.mod', 56)}
      <div className="tree-node" style={{ paddingLeft: 56 }}><span className="caret">▾</span><span className="icon">👥</span><span className="name">Команда</span></div>
      <div className="tree-node" style={{ paddingLeft: 72 }}><span className="caret">▾</span><span className="icon">🎯</span><span className="name">Цели</span></div>
      {GOALS_DATA.map((goal) => (
        <div key={goal.id} className={`tree-node goal ${goalClass(goal.status)}`} style={{ paddingLeft: 88 }}>
          <span className="icon">{goalIcon(goal.status)}</span>
          <span className="name">{goal.name}</span>
          <span className={`status-dot dot-${goalDot(goal.status)}`} />
        </div>
      ))}
      <div className="tree-node" style={{ paddingLeft: 72 }}><span className="caret">▾</span><span className="icon">📜</span><span className="name">Правила</span></div>
      {fileNode('backend/service1/team/rules/code-style.md', 'code-style.md', 88)}
      {fileNode('backend/service1/team/rules/review-checklist.md', 'review-checklist.md', 88)}
      <div className="tree-node" style={{ paddingLeft: 72 }}><span className="caret">▾</span><span className="icon">🧩</span><span className="name">Скилы</span></div>
      {fileNode('backend/service1/team/skills/test-generation.md', 'test-generation.md', 88)}
      {fileNode('backend/service1/team/skills/endpoint-scaffold.md', 'endpoint-scaffold.md', 88)}
      {sessionNode('orchestrator', sessionName('orchestrator', 'Оркестратор'), 72)}
      {sessionNode('executor', sessionName('executor', 'Исполнитель'), 72)}
      {sessionNode('reviewer', sessionName('reviewer', 'Ревьювер'), 72)}
      {sessionNode('tester', sessionName('tester', 'Тестировщик'), 72)}
      <div className="tree-node" style={{ paddingLeft: 40 }}><span className="caret">▸</span><span className="icon">📁</span><span className="name">Service2</span></div>
      <div className="tree-node" style={{ paddingLeft: 24 }}><span className="caret">▸</span><span className="icon">📁</span><span className="name">Frontend</span></div>
      <div className="tree-node" style={{ paddingLeft: 24 }}><span className="caret">▾</span><span className="icon">📁</span><span className="name">Devops</span></div>
      <div className="tree-node" style={{ paddingLeft: 40 }}><span className="caret">▸</span><span className="icon">📁</span><span className="name">Deploy</span></div>
    </>
  )

  const servicesView = (
    <>
      {services.map((service, index) => (
        <div className="service-item" key={service.name}>
          <span className={`status-dot dot-${service.status === 'running' ? 'running' : 'idle'}`} />
          <span className="name">{service.name} :{service.port}</span>
          <span className="status">{service.status}</span>
          <button onClick={() => onToggleService(index)}>{service.status === 'running' ? 'Стоп' : 'Старт'}</button>
        </div>
      ))}
    </>
  )

  const sessionsView = (
    <>
      {Object.entries(sessions).map(([id, session]) => (
        <div className="session-item" key={id} onClick={() => onOpenChat(id)}>
          <span className={`status-dot dot-${session.status}`} />
          <span className="name">@{session.name}</span>
          <span className="status">{session.role}</span>
        </div>
      ))}
    </>
  )

  const teamView = (
    <>
      <div className="section-title">Цели команды</div>
      {GOALS_DATA.map((goal) => (
        <div className="goal-item" key={goal.id}>
          <div className="goal-row">
            <span className="goal-id">{goal.id}</span>
            <span className="goal-name">{goal.name}</span>
            <span className={`goal-status ${goal.status}`}>{goal.status}</span>
          </div>
          <div className="goal-progress">
            <div className={`fill ${goal.status}`} style={{ width: `${goal.progress}%` }} />
          </div>
          <div style={{ fontSize: 10, color: 'var(--text-dim)', marginTop: 2 }}>
            {goal.meta} · {goal.progress}%
          </div>
        </div>
      ))}
      <div className="section-title">Роли команды</div>
      {TEAM_DATA.map((member) => (
        <div className="team-item" key={member.role} onClick={() => onOpenChat(member.session)}>
          <span className={`status-dot dot-${member.status}`} />
          <span className="name">{member.role}</span>
          <span className="status">@{sessionName(member.session, member.session)}</span>
        </div>
      ))}
    </>
  )

  const titles: Record<Activity, string> = {
    tree: 'Дерево проекта',
    services: 'Сервисы',
    tests: 'Тесты',
    sessions: 'Сессии',
    team: 'Команда и цели',
  }

  return (
    <aside className="sidebar">
      <div className="sidebar-header">{titles[activeActivity]}</div>
      <div className="sidebar-content">
        {activeActivity === 'tree' && tree}
        {activeActivity === 'services' && servicesView}
        {activeActivity === 'tests' && <TestTree nodes={TEST_TREE_DATA} />}
        {activeActivity === 'sessions' && sessionsView}
        {activeActivity === 'team' && teamView}
      </div>
    </aside>
  )
}
