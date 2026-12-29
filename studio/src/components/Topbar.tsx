import type { ModeConfig, ModeId } from '../modes'
import type { StudioView } from '../types'

interface Props {
  mode: ModeId
  modes: ModeConfig[]
  onModeChange: (mode: ModeId) => void
  view: StudioView
  onViewChange: (view: StudioView) => void
}

export function Topbar({ mode, modes, onModeChange, view, onViewChange }: Props) {
  return (
    <header className="topbar">
      <div className="selector">Проект: ОЗОН ▾</div>
      <div className="selector">Воркспейс: backend/service1 ▾</div>
      <label className="selector mode-selector">
        <span>Режим:</span>
        <select
          value={mode}
          aria-label="Режим работы"
          onChange={(event) => onModeChange(event.target.value as ModeId)}
        >
          {modes.map((item) => (
            <option key={item.id} value={item.id}>
              {item.icon} {item.label}
            </option>
          ))}
        </select>
      </label>
      <div className="view-switch" role="tablist" aria-label="Вид">
        <button
          type="button"
          className={view === 'shell' ? 'active' : ''}
          onClick={() => onViewChange('shell')}
        >
          Оболочка
        </button>
        <button
          type="button"
          className={view === 'focus' ? 'active' : ''}
          onClick={() => onViewChange('focus')}
        >
          Фокус
        </button>
      </div>
      <div className="spacer" />
      <div className="goal-progress">
        <span>Цель: 60%</span>
        <div className="progress-bar">
          <div className="fill" />
        </div>
      </div>
      <div className="status-badge">
        <span className="dot" /> running
      </div>
      <div className="selector">⚙</div>
    </header>
  )
}
