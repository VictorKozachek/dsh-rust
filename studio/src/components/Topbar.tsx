export function Topbar() {
  return (
    <header className="topbar">
      <div className="selector">Проект: ОЗОН ▾</div>
      <div className="selector">Воркспейс: backend/service1 ▾</div>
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
