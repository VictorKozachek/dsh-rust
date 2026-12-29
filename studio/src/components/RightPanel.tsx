import { useState } from 'react'
import { DB_CONNECTIONS, GIT_STATUS, GOALS, PLUGINS, TEAM, TRACKER_ISSUES } from '../data/mock'
import type { RightTab } from '../types'

interface Props {
  activeRight: RightTab
  tabs: RightTab[]
  onSelect: (tab: RightTab) => void
  onOpenFile: (path: string) => void
}

const TABS: { id: RightTab; label: string }[] = [
  { id: 'git', label: 'Git' },
  { id: 'tracker', label: 'Трекер' },
  { id: 'db', label: 'БД' },
  { id: 'plugins', label: 'Плагины' },
  { id: 'team', label: 'Команда' },
]

const GIT = GIT_STATUS as unknown as {
  branch: string
  ahead: number
  behind: number
  dirty: boolean
  files: { status: string; path: string }[]
}
const ISSUES = TRACKER_ISSUES as unknown as {
  key: string
  title: string
  status: string
  assignee: string
  priority: string
}[]
const DB = DB_CONNECTIONS as unknown as { name: string; access: string; status: string }[]
const PLUGIN_LIST = PLUGINS as unknown as { name: string; status: string }[]
const GOALS_DATA = GOALS as unknown as { id: string; name: string; progress: number; status: string; meta: string }[]
const TEAM_DATA = TEAM as unknown as { role: string; session: string; status: string }[]

export function RightPanel({ activeRight, tabs, onSelect, onOpenFile }: Props) {
  const [approval, setApproval] = useState<'pending' | 'approved' | 'rejected'>('pending')
  return (
    <aside className="right-panel">
      <div className="right-tabs">
        {TABS.filter((tab) => tabs.includes(tab.id)).map((tab) => (
          <div
            key={tab.id}
            className={`right-tab ${activeRight === tab.id ? 'active' : ''}`}
            onClick={() => onSelect(tab.id)}
          >
            {tab.label}
          </div>
        ))}
      </div>
      <div className="right-content">
        {activeRight === 'git' && (
          <>
            <div className="git-branch">
              <span>🌿</span>
              <span className="branch-name">{GIT.branch}</span>
              <span className="ahead">↑{GIT.ahead}</span>
              <span className="behind">↓{GIT.behind}</span>
            </div>
            <div className="section-title">Изменённые файлы ({GIT.files.length})</div>
            {GIT.files.map((file) => (
              <div className="git-file" key={file.path} onClick={() => onOpenFile(file.path)}>
                <span className={file.status === 'M' ? 'status-m' : file.status === 'A' ? 'status-a' : 'status-d'}>
                  {file.status}
                </span>
                <span className="path">{file.path}</span>
              </div>
            ))}
            <div className="section-title">Действия</div>
            <div className="git-file"><span style={{ color: 'var(--green)' }}>✓</span><span>Commit staged</span></div>
            <div className="git-file"><span style={{ color: 'var(--accent)' }}>↑</span><span>Push</span></div>
            <div className="git-file"><span style={{ color: 'var(--text-dim)' }}>↻</span><span>Fetch</span></div>
          </>
        )}

        {activeRight === 'tracker' && (
          <>
            <div className="section-title">Внешний трекер (Jira/YouTrack)</div>
            <div className="git-branch">
              <span>🔗</span>
              <span className="branch-name">ozon.atlassian.net</span>
              <span className="ahead">✓</span>
            </div>
            {ISSUES.map((issue) => (
              <div className="tracker-issue" key={issue.key}>
                <div className="issue-key">
                  {issue.key}{' '}
                  <span style={{ color: 'var(--text-dim)', fontWeight: 'normal' }}>{issue.status}</span>
                </div>
                <div className="issue-title">{issue.title}</div>
                <div className="issue-meta">{issue.assignee} · {issue.priority}</div>
              </div>
            ))}
            <div className="section-title">Синхронизация</div>
            <div className="git-file"><span style={{ color: 'var(--green)' }}>✓</span><span>Последняя синхронизация: 2 мин назад</span></div>
            <div className="git-file"><span style={{ color: 'var(--accent)' }}>↻</span><span>Синхронизировать сейчас</span></div>
          </>
        )}

        {activeRight === 'db' && (
          <>
            <div className="section-title">Коннекшены к БД</div>
            {DB.map((connection) => (
              <div className="db-conn" key={connection.name}>
                <span className={`status-dot dot-${connection.status === 'running' ? 'running' : 'idle'}`} />
                <span className="db-name">{connection.name}</span>
                <span className="db-access">{connection.access}</span>
              </div>
            ))}
            <div className="section-title">Запросы</div>
            <div className="git-file"><span style={{ color: 'var(--accent)' }}>▶</span><span>Новый запрос</span></div>
            <div className="git-file"><span style={{ color: 'var(--text-dim)' }}>📋</span><span>История запросов</span></div>
          </>
        )}

        {activeRight === 'plugins' && (
          <>
            <div className="section-title">Плагины</div>
            {PLUGIN_LIST.map((plugin) => (
              <div className="plugin-item" key={plugin.name}>
                <span className="plugin-name">{plugin.name}</span>
                <span className="plugin-status">{plugin.status}</span>
              </div>
            ))}
            <div className="section-title">Управление</div>
            <div className="git-file"><span style={{ color: 'var(--accent)' }}>+</span><span>Установить плагин</span></div>
            <div className="git-file"><span style={{ color: 'var(--text-dim)' }}>⚙</span><span>Настройки плагинов</span></div>
          </>
        )}

        {activeRight === 'team' && (
          <>
            <div className="section-title">Цель</div>
            {GOALS_DATA.slice(0, 2).map((goal) => (
              <div className="goal-item" key={goal.id}>
                <div className="goal-row">
                  <span className="goal-id">{goal.id}</span>
                  <span className="goal-name">{goal.name}</span>
                  <span className={`goal-status ${goal.status}`}>{goal.status}</span>
                </div>
                <div className="goal-progress">
                  <div className={`fill ${goal.status}`} style={{ width: `${goal.progress}%` }} />
                </div>
                <div className="goal-meta">{goal.meta} · {goal.progress}%</div>
              </div>
            ))}
            <div className="section-title">Команда</div>
            {TEAM_DATA.map((member) => (
              <div className="team-item" key={member.role}>
                <span className={`status-dot dot-${member.status}`} />
                <span className="name">{member.role}</span>
                <span className="status">@{member.session}</span>
              </div>
            ))}
            <div className="section-title">Одобрение человека</div>
            <div className="approval-card">
              <div className="approval-title">Слияние task/ORD-123</div>
              <div className="approval-text">
                Агент подготовил изменения. Merge в main выполняет только человек.
              </div>
              {approval === 'pending' ? (
                <div className="approval-actions">
                  <button className="approve" onClick={() => setApproval('approved')}>Одобрить</button>
                  <button className="reject" onClick={() => setApproval('rejected')}>Отклонить</button>
                </div>
              ) : (
                <div className={`approval-result ${approval}`}>
                  {approval === 'approved' ? 'Одобрено (демо)' : 'Отклонено (демо)'}
                </div>
              )}
              <div className="approval-hint">Это прототип: действие не отправляется на сервер.</div>
            </div>
          </>
        )}
      </div>
    </aside>
  )
}
