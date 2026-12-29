import { useEffect, useRef, useState, type ReactNode } from 'react'
import './rich-chat.css'
import type { ChatAttachment, ChatBlock, RichMessage } from './chat-data'

type IconName =
  | 'think'
  | 'terminal'
  | 'copy'
  | 'check'
  | 'error'
  | 'chevron'
  | 'attach'
  | 'send'
  | 'stop'
  | 'model'
  | 'user'

const ICONS: Record<IconName, ReactNode> = {
  think: (
    <>
      <path d="M12 3l1.8 4.7L18.5 9l-4.7 1.8L12 15.5l-1.8-4.7L5.5 9l4.7-1.3L12 3Z" />
      <path d="M19 15l.8 2.2L22 18l-2.2.8L19 21l-.8-2.2L16 18l2.2-.8L19 15Z" />
    </>
  ),
  terminal: <path d="m5 7 5 5-5 5M12 17h7" />,
  copy: (
    <>
      <rect x="8" y="8" width="11" height="11" rx="2" />
      <path d="M6 16H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
    </>
  ),
  check: <path d="m5 12 4 4L19 6" />,
  error: (
    <>
      <circle cx="12" cy="12" r="9" />
      <path d="m9 9 6 6M15 9l-6 6" />
    </>
  ),
  chevron: <path d="m6 9 6 6 6-6" />,
  attach: <path d="m20 11-8.5 8.5a4 4 0 0 1-5.7-5.7L14.5 5a3 3 0 0 1 4.2 4.2L10 18a1.5 1.5 0 0 1-2.1-2.1l7.8-7.8" />,
  send: (
    <>
      <path d="m22 2-7 20-4-9-9-4Z" />
      <path d="M22 2 11 13" />
    </>
  ),
  stop: <rect x="6" y="6" width="12" height="12" rx="2" />,
  model: (
    <>
      <circle cx="12" cy="12" r="4" />
      <path d="M12 3v3M12 18v3M3 12h3M18 12h3M5.6 5.6l2.1 2.1M16.3 16.3l2.1 2.1M18.4 5.6l-2.1 2.1M7.7 16.3l-2.1 2.1" />
    </>
  ),
  user: (
    <>
      <circle cx="12" cy="8" r="3.5" />
      <path d="M5 21a7 7 0 0 1 14 0" />
    </>
  ),
}

function Icon({ name, size = 16 }: { name: IconName; size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.7"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {ICONS[name]}
    </svg>
  )
}

function Inline({ text }: { text: string }) {
  const parts = text.split(/(\*\*[^*]+\*\*|`[^`]+`)/g)
  return (
    <>
      {parts.map((part, index) => {
        if (part.startsWith('**') && part.endsWith('**') && part.length > 4) {
          return <strong key={index}>{part.slice(2, -2)}</strong>
        }
        if (part.startsWith('`') && part.endsWith('`') && part.length > 2) {
          return <code key={index}>{part.slice(1, -1)}</code>
        }
        return <span key={index}>{part}</span>
      })}
    </>
  )
}

function Markdown({ text }: { text: string }) {
  const parts = text.split('```')
  return (
    <div className="v3-md">
      {parts.map((part, partIndex) => {
        if (partIndex % 2 === 1) {
          const newline = part.indexOf('\n')
          const code = newline === -1 ? part : part.slice(newline + 1)
          return <pre className="v3-md-code" key={partIndex}><code>{code}</code></pre>
        }
        return part.split('\n').map((line, lineIndex) => {
          const key = `${partIndex}-${lineIndex}`
          if (line.trim() === '') return <div className="v3-md-gap" key={key} />
          if (line.startsWith('- ')) {
            return <div className="v3-md-li" key={key}><span>•</span><span><Inline text={line.slice(2)} /></span></div>
          }
          if (line.startsWith('### ')) return <h4 key={key}><Inline text={line.slice(4)} /></h4>
          if (line.startsWith('## ')) return <h3 key={key}><Inline text={line.slice(3)} /></h3>
          if (line.startsWith('# ')) return <h2 key={key}><Inline text={line.slice(2)} /></h2>
          return <p key={key}><Inline text={line} /></p>
        })
      })}
    </div>
  )
}

function formatDuration(ms: number): string {
  const seconds = Math.round(ms / 100) / 10
  if (seconds < 60) return `${seconds.toFixed(1)} с`
  const whole = Math.round(seconds)
  return `${Math.floor(whole / 60)} мин ${whole % 60} с`
}

function messageText(message: RichMessage): string {
  return message.blocks
    .map((block) => (block.kind === 'text' || block.kind === 'notice' ? block.text : ''))
    .filter(Boolean)
    .join('\n\n')
}

function CopyButton({ text }: { text: string }) {
  const [copied, setCopied] = useState(false)
  return (
    <button
      type="button"
      className="v3-rich-icon-btn"
      title={copied ? 'Скопировано' : 'Скопировать'}
      aria-label={copied ? 'Скопировано' : 'Скопировать сообщение'}
      onClick={() => {
        if (navigator.clipboard) {
          void navigator.clipboard.writeText(text).then(() => {
            setCopied(true)
            window.setTimeout(() => setCopied(false), 1400)
          }).catch(() => undefined)
        }
      }}
    >
      <Icon name={copied ? 'check' : 'copy'} size={14} />
    </button>
  )
}

function ReasoningBlock({ block }: { block: Extract<ChatBlock, { kind: 'reasoning' }> }) {
  const [open, setOpen] = useState(false)
  const summary = (block.text.split('\n')[0] ?? '').replaceAll('**', '')
  return (
    <div className={`v3-reasoning ${block.running ? 'running' : ''} ${open ? 'open' : ''}`}>
      <button type="button" className="v3-reasoning-head" aria-expanded={open} onClick={() => setOpen((value) => !value)}>
        <span className="v3-reasoning-icon"><Icon name="think" size={15} /></span>
        <span className="v3-reasoning-title">Размышления</span>
        {!open && <span className={`v3-reasoning-summary ${block.running ? 'shimmer' : ''}`}>{block.running ? 'думает…' : summary}</span>}
        {block.running && open && <span className="v3-reasoning-running">идёт…</span>}
        <span className="v3-reasoning-chevron"><Icon name="chevron" size={14} /></span>
      </button>
      {open && (
        <div className="v3-reasoning-body">
          <Markdown text={block.text} />
        </div>
      )}
    </div>
  )
}

function CommandBlock({ block }: { block: Extract<ChatBlock, { kind: 'command' }> }) {
  const [open, setOpen] = useState(false)
  const canOpen = Boolean(block.output)
  const statusLabel = block.status === 'running' ? 'выполняется' : block.status === 'error' ? 'ошибка' : 'готово'
  return (
    <div className={`v3-command ${block.status}`}>
      <button
        type="button"
        className="v3-command-head"
        aria-expanded={canOpen ? open : undefined}
        onClick={() => { if (canOpen) setOpen((value) => !value) }}
      >
        <span className="v3-command-icon"><Icon name="terminal" size={15} /></span>
        <span className="v3-command-name">{block.name}</span>
        {block.summary && <span className="v3-command-summary">{block.summary}</span>}
        <span className={`v3-command-status ${block.status}`}>
          {block.status === 'running' ? <span className="v3-spinner" /> : <Icon name={block.status === 'error' ? 'error' : 'check'} size={13} />}
          {statusLabel}
          {block.durationMs !== undefined && <span className="v3-command-duration">{formatDuration(block.durationMs)}</span>}
        </span>
        {canOpen && <span className="v3-command-chevron"><Icon name="chevron" size={13} /></span>}
      </button>
      {open && block.output && <pre className="v3-command-output">{block.output}</pre>}
    </div>
  )
}

function MessageBlock({ block }: { block: ChatBlock }) {
  if (block.kind === 'reasoning') return <ReasoningBlock block={block} />
  if (block.kind === 'command') return <CommandBlock block={block} />
  if (block.kind === 'notice') {
    return <div className="v3-rich-notice"><Icon name="error" size={13} />{block.text}</div>
  }
  return <div className="v3-rich-text"><Markdown text={block.text} /></div>
}

function MessageActions({ message }: { message: RichMessage }) {
  const commands = message.blocks.filter((block) => block.kind === 'command').length
  return (
    <div className="v3-rich-actions">
      <CopyButton text={messageText(message)} />
      {message.tokens !== undefined && <span className="v3-rich-meta">{message.tokens.toLocaleString('ru-RU')} токенов</span>}
      {message.ms !== undefined && <span className="v3-rich-meta">{formatDuration(message.ms)}</span>}
      {commands > 0 && <span className="v3-rich-meta">{commands} {commands === 1 ? 'команда' : 'команды'}</span>}
    </div>
  )
}

const SLASH_COMMANDS = [
  { command: '/plan', hint: 'Составить план задачи' },
  { command: '/compact', hint: 'Сжать контекст' },
  { command: '/help', hint: 'Показать команды' },
  { command: '/clear', hint: 'Очистить чат' },
]

interface Props {
  sessionName: string
  sessionRole: string
  messages: RichMessage[]
  busy: boolean
  compact?: boolean
  onSend: (text: string, attachments: ChatAttachment[]) => void
  onStop: () => void
}

export function RichChat({ sessionName, sessionRole, messages, busy, compact = false, onSend, onStop }: Props) {
  const [draft, setDraft] = useState('')
  const [attachments, setAttachments] = useState<ChatAttachment[]>([])
  const [model, setModel] = useState('local/qwen2.5-coder')
  const scrollRef = useRef<HTMLDivElement>(null)
  const inputRef = useRef<HTMLTextAreaElement>(null)
  const fileInputRef = useRef<HTMLInputElement>(null)
  const [slashOpen, setSlashOpen] = useState(false)

  useEffect(() => {
    const element = scrollRef.current
    if (element) element.scrollTop = element.scrollHeight
  }, [messages, busy])

  useEffect(() => {
    setSlashOpen(draft.startsWith('/'))
  }, [draft])

  const send = () => {
    const value = draft.trim()
    if (!value || busy) return
    onSend(value, attachments)
    setDraft('')
    setAttachments([])
    setSlashOpen(false)
    inputRef.current?.focus()
  }

  const addAttachments = (list: FileList | null) => {
    if (!list) return
    const next: ChatAttachment[] = Array.from(list).map((file) => ({
      name: file.name,
      size: file.size > 1024 ? `${Math.round(file.size / 1024)} КБ` : `${file.size} Б`,
    }))
    setAttachments((previous) => [...previous, ...next])
  }

  return (
    <section className={`v3-card v3-rich-chat ${compact ? 'compact' : ''}`}>
      <div className="v3-rich-head">
        <div className="v3-rich-head-title">
          <span className="v3-rich-head-icon"><Icon name="think" size={15} /></span>
          <span>Диалог с агентом</span>
          <span className="v3-rich-head-session">@{sessionName}</span>
        </div>
        <div className="v3-rich-head-meta">
          <span className={`v3-rich-live ${busy ? 'busy' : ''}`}><span />{busy ? 'работает' : 'онлайн'}</span>
          <span className="v3-rich-role">{sessionRole}</span>
        </div>
      </div>

      <div className="v3-rich-scroll" ref={scrollRef}>
        {messages.length === 0 && <div className="v3-rich-empty">Напишите агенту — он покажет размышления, команды и результат.</div>}
        {messages.map((message) => (
          <div className={`v3-rich-msg ${message.role}`} key={message.id}>
            {message.role === 'user' ? (
              <>
                <div className="v3-rich-user-bubble">
                  {message.attachments && message.attachments.length > 0 && (
                    <div className="v3-rich-attachments">
                      {message.attachments.map((file) => (
                        <span className="v3-rich-attachment" key={file.name}><Icon name="attach" size={12} />{file.name}{file.size ? <small>{file.size}</small> : null}</span>
                      ))}
                    </div>
                  )}
                  {message.blocks.map((block, index) => block.kind === 'text' ? <Markdown key={index} text={block.text} /> : <MessageBlock key={index} block={block} />)}
                </div>
                <div className="v3-rich-user-meta"><Icon name="user" size={12} /><span>{message.author}</span><span>{message.time}</span><CopyButton text={messageText(message)} /></div>
              </>
            ) : (
              <>
                <div className="v3-rich-assistant-head">
                  <span className="v3-rich-assistant-avatar">DS</span>
                  <span className="v3-rich-assistant-name">{message.author}</span>
                  {message.running && <span className="v3-rich-running-label"><span className="v3-spinner" />работает</span>}
                  <span className="v3-rich-assistant-time">{message.time}</span>
                </div>
                <div className="v3-rich-blocks">
                  {message.blocks.map((block, index) => <MessageBlock block={block} key={index} />)}
                </div>
                <MessageActions message={message} />
              </>
            )}
          </div>
        ))}
        {busy && <div className="v3-rich-thinking"><span className="v3-spinner" />Агент выполняет шаги…</div>}
      </div>

      <div className="v3-rich-composer">
        {attachments.length > 0 && (
          <div className="v3-rich-drafts">
            {attachments.map((file, index) => (
              <button type="button" className="v3-rich-draft-file" key={`${file.name}-${index}`} onClick={() => setAttachments((previous) => previous.filter((_, current) => current !== index))}>
                <Icon name="attach" size={12} />{file.name}<span>×</span>
              </button>
            ))}
          </div>
        )}
        <div className="v3-rich-input-row">
          <button type="button" className="v3-rich-tool" title="Прикрепить файл" aria-label="Прикрепить файл" onClick={() => fileInputRef.current?.click()}>
            <Icon name="attach" size={16} />
          </button>
          <input ref={fileInputRef} type="file" multiple hidden onChange={(event) => addAttachments(event.target.files)} />
          <textarea
            ref={inputRef}
            className="v3-rich-input"
            value={draft}
            rows={1}
            onChange={(event) => setDraft(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === 'Enter' && !event.shiftKey) {
                event.preventDefault()
                send()
              }
            }}
            placeholder={busy ? 'Агент работает…' : 'Написать агенту…  / — команды'}
            aria-label="Сообщение агенту"
          />
          {busy ? (
            <button type="button" className="v3-rich-stop" title="Остановить" aria-label="Остановить" onClick={onStop}><Icon name="stop" size={15} /></button>
          ) : (
            <button type="button" className="v3-rich-send" title="Отправить" aria-label="Отправить" disabled={!draft.trim()} onClick={send}><Icon name="send" size={15} /></button>
          )}
        </div>
        {slashOpen && (
          <div className="v3-slash-menu">
            {SLASH_COMMANDS.filter((item) => item.command.startsWith(draft.trim().split(' ')[0])).map((item) => (
              <button type="button" key={item.command} className="v3-slash-item" onClick={() => { setDraft(`${item.command} `); inputRef.current?.focus() }}>
                <code>{item.command}</code><span>{item.hint}</span>
              </button>
            ))}
          </div>
        )}
        <div className="v3-rich-composer-meta">
          <label className="v3-rich-model"><Icon name="model" size={12} /><select value={model} onChange={(event) => setModel(event.target.value)} aria-label="Модель"><option>local/qwen2.5-coder</option><option>deepseek-v4.1-flash</option></select></label>
          <span>Контекст 34%</span>
          <span>18.4 tok/s</span>
          <span className="v3-rich-enter">Enter — отправить · Shift+Enter — новая строка</span>
        </div>
      </div>
    </section>
  )
}
