import { useState } from 'react'
import { ActivityBar } from './components/ActivityBar'
import { BottomPanel } from './components/BottomPanel'
import { Center } from './components/Center'
import { FocusView } from './components/FocusView'
import { RightPanel } from './components/RightPanel'
import { Sidebar } from './components/Sidebar'
import { StatusBar } from './components/StatusBar'
import { Tabs } from './components/Tabs'
import { Topbar } from './components/Topbar'
import { FILES, SERVICES, SESSIONS } from './data/mock'
import { DEFAULT_MODE_ID, MODES, findMode, type ModeId } from './modes'
import type {
  Activity,
  BottomTab,
  FileInfo,
  RightTab,
  Service,
  SessionsMap,
  StudioView,
  Tab,
} from './types'

const SESSIONS_DATA = SESSIONS as unknown as SessionsMap
const SERVICES_DATA = SERVICES as unknown as Service[]
const FILES_DATA = FILES as unknown as Record<string, FileInfo>

const INITIAL_FILE = 'backend/service1/src/handler.go'
const INITIAL_TAB: Tab = {
  id: `editor:${INITIAL_FILE}`,
  type: 'editor',
  title: 'handler.go',
  icon: '📄',
  file: INITIAL_FILE,
  modified: true,
}

function nowTime(): string {
  const now = new Date()
  return `${String(now.getHours()).padStart(2, '0')}:${String(now.getMinutes()).padStart(2, '0')}`
}

export default function App() {
  const [mode, setMode] = useState<ModeId>(DEFAULT_MODE_ID)
  const [view, setView] = useState<StudioView>('focus')
  const [activeActivity, setActiveActivity] = useState<Activity>('tree')
  const [tabs, setTabs] = useState<Tab[]>([INITIAL_TAB])
  const [activeTab, setActiveTab] = useState<string | null>(INITIAL_TAB.id)
  const [sessions, setSessions] = useState<SessionsMap>(SESSIONS_DATA)
  const [services, setServices] = useState<Service[]>(SERVICES_DATA)
  const [activeBottom, setActiveBottom] = useState<BottomTab>('terminal')
  const [bottomCollapsed, setBottomCollapsed] = useState(false)
  const [activeRight, setActiveRight] = useState<RightTab>('team')
  const modeConfig = findMode(mode)

  const openFile = (path: string) => {
    setView('shell')
    const file = FILES_DATA[path]
    if (!file) return
    const id = `editor:${path}`
    setTabs((previous) =>
      previous.some((tab) => tab.id === id)
        ? previous
        : [
            ...previous,
            {
              id,
              type: 'editor' as const,
              title: file.name,
              icon: '📄',
              file: path,
              modified: file.git === 'modified',
            },
          ],
    )
    setActiveTab(id)
  }

  const openChat = (sessionId: string) => {
    setView('shell')
    const session = sessions[sessionId]
    if (!session) return
    const id = `chat:${sessionId}`
    setTabs((previous) =>
      previous.some((tab) => tab.id === id)
        ? previous
        : [
            ...previous,
            {
              id,
              type: 'chat' as const,
              title: `Чат @${session.name}`,
              icon: '💬',
              session: sessionId,
            },
          ],
    )
    setActiveTab(id)
  }

  const openKanban = () => {
    setView('shell')
    const id = 'kanban:main'
    setTabs((previous) =>
      previous.some((tab) => tab.id === id)
        ? previous
        : [...previous, { id, type: 'kanban' as const, title: 'Kanban', icon: '📋' }],
    )
    setActiveTab(id)
  }

  const closeTab = (tabId: string) => {
    const next = tabs.filter((tab) => tab.id !== tabId)
    setTabs(next)
    if (activeTab === tabId) {
      setActiveTab(next.length ? next[next.length - 1].id : null)
    }
  }

  const sendMessage = (sessionId: string, text: string) => {
    const time = nowTime()
    setSessions((previous) => {
      const session = previous[sessionId]
      if (!session) return previous
      return {
        ...previous,
        [sessionId]: {
          ...session,
          messages: [...session.messages, { author: 'Вы', text, time, type: 'user' }],
        },
      }
    })

    window.setTimeout(() => {
      setSessions((previous) => {
        const session = previous[sessionId]
        if (!session) return previous
        return {
          ...previous,
          [sessionId]: {
            ...session,
            messages: [
              ...session.messages,
              {
                author: session.name,
                text: `Принял: "${text}". Работаю над этим.`,
                time: nowTime(),
                type: 'agent',
              },
            ],
          },
        }
      })
    }, 800)
  }

  const toggleService = (index: number) => {
    setServices((previous) =>
      previous.map((service, current) =>
        current === index
          ? { ...service, status: service.status === 'running' ? 'stopped' : 'running' }
          : service,
      ),
    )
  }

  const changeView = (nextView: StudioView) => {
    setView(nextView)
    if (nextView === 'focus') {
      setActiveRight('team')
      setBottomCollapsed(true)
    } else {
      setBottomCollapsed(false)
    }
  }

  const changeMode = (nextMode: ModeId) => {
    const config = findMode(nextMode)
    setView('shell')
    setMode(nextMode)
    setActiveActivity(config.defaultActivity)
    setActiveRight(config.rightTabs[0] ?? 'plugins')
    setActiveBottom(config.bottomTabs[0] ?? 'output')
  }

  const active = tabs.find((tab) => tab.id === activeTab)

  return (
    <>
      <Topbar mode={mode} modes={MODES} onModeChange={changeMode} view={view} onViewChange={changeView} />
      <div className="app-body">
        <ActivityBar active={activeActivity} activities={modeConfig.activities} onChange={setActiveActivity} />
        <Sidebar
          activeActivity={activeActivity}
          sessions={sessions}
          services={services}
          onOpenFile={openFile}
          onOpenChat={openChat}
          onOpenKanban={openKanban}
          onToggleService={toggleService}
        />
        <main className="center-area">
          {view === 'shell' ? (
            <>
              <Tabs
                tabs={tabs}
                activeTab={activeTab}
                onSelect={setActiveTab}
                onClose={closeTab}
                onAdd={openKanban}
              />
              <Center activeTab={active} sessions={sessions} onSend={sendMessage} />
              <BottomPanel
                activeBottom={activeBottom}
                tabs={modeConfig.bottomTabs}
                collapsed={bottomCollapsed}
                onSelect={setActiveBottom}
                onToggleCollapse={() => setBottomCollapsed((value) => !value)}
              />
            </>
          ) : (
            <FocusView
              session={sessions.executor}
              onSend={(text) => sendMessage('executor', text)}
            />
          )}
        </main>
        <RightPanel activeRight={activeRight} tabs={modeConfig.rightTabs} onSelect={setActiveRight} onOpenFile={openFile} />
      </div>
      <StatusBar />
    </>
  )
}
