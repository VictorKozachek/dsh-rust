import type { ModeConfig, ModeId } from '../modes'

interface Props {
  mode: ModeId
  modes: ModeConfig[]
  onModeChange: (mode: ModeId) => void
}

export function Topbar({ mode, modes, onModeChange }: Props) {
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
