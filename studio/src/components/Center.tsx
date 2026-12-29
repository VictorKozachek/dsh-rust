import { useEffect, useRef, useState } from 'react'
import { FILES, KANBAN_COLUMNS } from '../data/mock'
import type { FileInfo, KanbanColumn, Session, Tab } from '../types'

function escapeHtml(text: string): string {
  return text
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;')
}

function highlightCode(code: string, language: string): string {
  const escaped = escapeHtml(code)
  if (language === 'Markdown') {
    return escaped
      .replace(/^(#+ .*)$/gm, '<span class="kw">$1</span>')
      .replace(/^(- .*)$/gm, '<span class="str">$1</span>')
      .replace(/(\[.\] )/g, '<span class="fn">$1</span>')
  }
  return escaped
    .replace(
      /\b(package|import|func|type|struct|var|if|return|for|range|go|defer|nil)\b/g,
      '<span class="kw">$1</span>',
    )
    .replace(/\b(http|json|fmt|context|error)\b/g, '<span class="type">$1</span>')
    .replace(/(&quot;[^&]*&quot;)/g, '<span class="str">$1</span>')
    .replace(/\/\/.*$/gm, '<span class="cm">$&</span>')
    .replace(/\b(\d+)\b/g, '<span class="num">$1</span>')
}

function Editor({ file, path }: { file: FileInfo; path: string }) {
  const lines = file.content.split('\n')
  const highlighted = highlightCode(file.content, file.language)
  const hlLines = highlighted.split('\n')
  const activeLine = Math.min(18, lines.length - 1)

  const gitBadge =
    file.git === 'modified' ? (
      <span className="git-badge modified">M</span>
    ) : file.git === 'added' ? (
      <span className="git-badge added">A</span>
    ) : null

  return (
    <div className="editor-container">
      <div className="editor-breadcrumb">
        <span className="path">{path}</span>
        {gitBadge}
        <span className="git-badge">{file.language}</span>
        <span className="git-badge">LSP: gopls ✓</span>
      </div>
      <div className="editor-body">
        <div className="line-numbers-col">
          {lines.map((_, index) => (
            <span key={index} className={`ln ${index === activeLine ? 'current' : ''}`}>
              {index + 1}
            </span>
          ))}
        </div>
        <div className="code-col">
          {hlLines.map((line, index) => (
            <div key={index} className={`code-line ${index === activeLine ? 'highlight' : ''}`}>
              <span
                className="line-content"
                dangerouslySetInnerHTML={{
                  __html: line + (index === activeLine ? '<span class="cursor"></span>' : ''),
                }}
              />
            </div>
          ))}
        </div>
      </div>
      <div className="editor-status">
        <span className="item ok">LSP: gopls ✓</span>
        <span className="item">Ln 19, Col 5</span>
        <span className="item">{file.language}</span>
        <span className="item">UTF-8</span>
        <span className="item">LF</span>
        <span className="item" style={{ marginLeft: 'auto' }}>{file.name}</span>
      </div>
    </div>
  )
}

export function Chat({ session, onSend }: { session: Session; onSend: (text: string) => void }) {
  const [text, setText] = useState('')
  const messagesRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    const element = messagesRef.current
    if (element) element.scrollTop = element.scrollHeight
  }, [session.messages.length])

  const send = () => {
    const value = text.trim()
    if (!value) return
    onSend(value)
    setText('')
  }

  return (
    <div className="chat-container">
      <div className="chat-header">
        <span className="session-name">@{session.name}</span>
        <span className={`status-dot dot-${session.status}`} />
        <span>{session.role}</span>
      </div>
      <div className="chat-messages" ref={messagesRef}>
        {session.messages.map((message, index) => (
          <div key={index} className={`chat-msg ${message.type}`}>
            <div className="author">
              {message.author}
              <span className="time">{message.time}</span>
            </div>
            <div>{message.text}</div>
          </div>
        ))}
      </div>
      <div className="chat-input-bar">
        <input
          type="text"
          id="chat-input"
          placeholder="Написать сообщение..."
          value={text}
          onChange={(event) => setText(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === 'Enter') send()
          }}
        />
        <button id="chat-send" onClick={send}>Отправить</button>
      </div>
    </div>
  )
}

function Kanban({ columns }: { columns: KanbanColumn[] }) {
  return (
    <div className="kanban-container">
      {columns.map((column) => (
        <div className="kanban-column" key={column.key}>
          <div className="kanban-column-header">
            <span>
              <span className="col-dot" style={{ background: column.dot }} />
              {column.name}
            </span>
            <span className="count">{column.count}</span>
          </div>
          <div className="kanban-cards">
            {column.cards.length ? (
              column.cards.map((card) => {
                const cardClass =
                  column.key === 'in-progress'
                    ? 'in-progress'
                    : column.key === 'review'
                      ? 'review'
                      : column.key === 'merged'
                        ? 'done'
                        : column.key === 'backlog'
                          ? 'backlog'
                          : ''
                return (
                  <div className={`kanban-card ${cardClass}`} key={card.id}>
                    <div className="card-header">
                      <span className="card-id">{card.id}</span>
                      {card.lead && <span className="lead">{card.lead}</span>}
                    </div>
                    <div className="card-title">{card.title}</div>
                    {card.action && <div className="card-action">{card.action}</div>}
                  </div>
                )
              })
            ) : (
              <div style={{ color: 'var(--text-dim)', fontSize: 11, padding: 8 }}>Пусто</div>
            )}
          </div>
        </div>
      ))}
    </div>
  )
}

interface Props {
  activeTab: Tab | undefined
  sessions: Record<string, Session>
  onSend: (sessionId: string, text: string) => void
}

const COLUMNS = KANBAN_COLUMNS as unknown as KanbanColumn[]
const FILES_DATA = FILES as unknown as Record<string, FileInfo>

export function Center({ activeTab, sessions, onSend }: Props) {
  if (!activeTab) {
    return (
      <div className="tab-content">
        <div style={{ flex: 1, display: 'flex', alignItems: 'center', justifyContent: 'center', color: 'var(--text-dim)', fontSize: 14 }}>
          Выберите файл, чат или канбан
        </div>
      </div>
    )
  }

  if (activeTab.type === 'editor') {
    const file = activeTab.file ? FILES_DATA[activeTab.file] : undefined
    return (
      <div className="tab-content">
        {file && activeTab.file ? <Editor file={file} path={activeTab.file} /> : <div>Файл не найден</div>}
      </div>
    )
  }

  if (activeTab.type === 'chat') {
    const session = activeTab.session ? sessions[activeTab.session] : undefined
    return (
      <div className="tab-content">
        {session && activeTab.session ? (
          <Chat session={session} onSend={(text) => onSend(activeTab.session as string, text)} />
        ) : (
          <div>Сессия не найдена</div>
        )}
      </div>
    )
  }

  return (
    <div className="tab-content">
      <Kanban columns={COLUMNS} />
    </div>
  )
}
