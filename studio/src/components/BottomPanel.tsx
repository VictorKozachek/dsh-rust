import { TEST_TREE } from '../data/mock'
import type { BottomTab } from '../types'
import { TestTree, type TestNode } from './TestTree'

interface Props {
  activeBottom: BottomTab
  tabs: BottomTab[]
  collapsed: boolean
  onSelect: (tab: BottomTab) => void
  onToggleCollapse: () => void
}

const TEST_TREE_DATA = TEST_TREE as unknown as TestNode[]

const TABS: { id: BottomTab; label: string; badge?: string }[] = [
  { id: 'terminal', label: 'Терминал' },
  { id: 'problems', label: 'Проблемы', badge: '2' },
  { id: 'debug', label: 'Отладка' },
  { id: 'output', label: 'Вывод' },
  { id: 'tests', label: 'Тесты' },
]

export function BottomPanel({ activeBottom, tabs, collapsed, onSelect, onToggleCollapse }: Props) {
  return (
    <div className={`bottom-panel ${collapsed ? 'collapsed' : ''}`}>
      <div className="bottom-tabs">
        {TABS.filter((tab) => tabs.includes(tab.id)).map((tab) => (
          <div
            key={tab.id}
            className={`bottom-tab ${activeBottom === tab.id ? 'active' : ''}`}
            onClick={() => onSelect(tab.id)}
          >
            {tab.label}
            {tab.badge && <span className="badge err">{tab.badge}</span>}
          </div>
        ))}
        <div className="spacer" />
        <div className="collapse-btn" onClick={onToggleCollapse} title="Свернуть">
          {collapsed ? '▸' : '▾'}
        </div>
      </div>
      <div className="bottom-content">
        {collapsed ? null : activeBottom === 'terminal' ? (
          <>
            <div className="terminal-line"><span className="prompt">➜</span> <span className="cmd">go test ./...</span></div>
            <div className="terminal-line"><span className="ok">ok  </span> github.com/ozon/service1/src         2.14s</div>
            <div className="terminal-line"><span className="err">FAIL</span> github.com/ozon/service1/src [build failed]</div>
            <div className="terminal-line"><span className="prompt">➜</span> <span className="cmd">go build ./...</span></div>
            <div className="terminal-line"><span className="ok">✓ build succeeded</span></div>
            <div className="terminal-line"><span className="prompt">➜</span> <span className="cmd">go run main.go</span></div>
            <div className="terminal-line"><span className="warn">Starting server on :8080...</span></div>
          </>
        ) : activeBottom === 'problems' ? (
          <>
            <div className="problem-line"><span className="sev err">error</span><span className="loc">handler.go:19</span><span className="msg">необработанная ошибка err (go vet: unhandled error)</span></div>
            <div className="problem-line"><span className="sev warn">warning</span><span className="loc">handler.go:20</span><span className="msg">TODO: добавить валидацию</span></div>
          </>
        ) : activeBottom === 'debug' ? (
          <>
            <div className="terminal-line">Нет активной сессии отладки.</div>
            <div className="terminal-line">Нажмите <span className="cmd">F5</span>, чтобы начать отладку.</div>
          </>
        ) : activeBottom === 'output' ? (
          <>
            <div className="terminal-line"><span className="dim">[LSP] gopls: connected, 2 projects</span></div>
            <div className="terminal-line"><span className="dim">[LLM] local/ollama: qwen2.5-coder:14b loaded</span></div>
            <div className="terminal-line"><span className="dim">[SSE] connected to dsh-server:7822</span></div>
            <div className="terminal-line"><span className="dim">[Memory] 1247 записей, 38 shared, 12 normative</span></div>
          </>
        ) : (
          <TestTree nodes={TEST_TREE_DATA} />
        )}
      </div>
    </div>
  )
}
