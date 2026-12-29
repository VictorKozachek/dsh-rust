export function StatusBar() {
  return (
    <footer className="status-bar">
      <span className="status-item ok">LSP: gopls ✓</span>
      <span className="status-item">LLM: local/ollama</span>
      <span className="status-item warn">Бюджет: 70%</span>
      <span className="status-item ok">SSE: connected</span>
      <span style={{ marginLeft: 'auto' }}>Ln 19, Col 5 · Go · UTF-8</span>
    </footer>
  )
}
