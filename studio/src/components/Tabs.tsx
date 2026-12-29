import type { Tab } from '../types'

interface Props {
  tabs: Tab[]
  activeTab: string | null
  onSelect: (id: string) => void
  onClose: (id: string) => void
  onAdd: () => void
}

export function Tabs({ tabs, activeTab, onSelect, onClose, onAdd }: Props) {
  return (
    <div className="tab-bar">
      {tabs.map((tab) => (
        <div
          key={tab.id}
          className={`tab ${activeTab === tab.id ? 'active' : ''}`}
          onClick={() => onSelect(tab.id)}
        >
          <span className="tab-icon">{tab.icon}</span>
          {tab.title}
          {tab.modified && <span className="modified-dot" />}
          <span
            className="close"
            onClick={(event) => {
              event.stopPropagation()
              onClose(tab.id)
            }}
          >
            ×
          </span>
        </div>
      ))}
      <div className="tab-add" onClick={onAdd}>+</div>
    </div>
  )
}
