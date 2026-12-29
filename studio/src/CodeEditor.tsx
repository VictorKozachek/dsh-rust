import { useRef } from 'react'
import Prism from 'prismjs'
import 'prismjs/components/prism-go'
import 'prismjs/components/prism-markdown'
import 'prismjs/components/prism-typescript'
import 'prismjs/components/prism-json'
import 'prismjs/components/prism-bash'
import 'prismjs/components/prism-jsx'

const LANGUAGE_MAP: Record<string, string> = {
  Go: 'go',
  'Go Module': 'go',
  Markdown: 'markdown',
  TypeScript: 'typescript',
  JavaScript: 'javascript',
  TSX: 'jsx',
  JSX: 'jsx',
  JSON: 'json',
  Bash: 'bash',
  Shell: 'bash',
}

function normalizeLanguage(language: string): string {
  return LANGUAGE_MAP[language] ?? language.toLowerCase()
}

function escapeHtml(value: string): string {
  return value.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;')
}

export function CodeEditor({
  value,
  language,
  ariaLabel = 'Редактор кода',
  onChange,
}: {
  value: string
  language: string
  ariaLabel?: string
  onChange: (value: string) => void
}) {
  const highlightRef = useRef<HTMLPreElement>(null)
  const linesRef = useRef<HTMLDivElement>(null)
  const lang = normalizeLanguage(language)
  const grammar = Prism.languages[lang]
  const html = grammar ? Prism.highlight(value, grammar, lang) : escapeHtml(value)
  const lineCount = value.split('\n').length

  return (
    <div className="v3-editor">
      <div className="v3-line-numbers" ref={linesRef} aria-hidden="true">
        {Array.from({ length: lineCount }, (_, index) => <span key={index}>{index + 1}</span>)}
      </div>
      <div className="v3-code-pane">
        <pre className="v3-code-highlight" ref={highlightRef} aria-hidden="true">
          <code className={`language-${lang}`} dangerouslySetInnerHTML={{ __html: html || ' ' }} />
        </pre>
        <textarea
          className="v3-code-input"
          value={value}
          spellCheck={false}
          aria-label={ariaLabel}
          onChange={(event) => onChange(event.target.value)}
          onScroll={(event) => {
            const target = event.currentTarget
            if (highlightRef.current) {
              highlightRef.current.scrollTop = target.scrollTop
              highlightRef.current.scrollLeft = target.scrollLeft
            }
            if (linesRef.current) linesRef.current.scrollTop = target.scrollTop
          }}
        />
      </div>
    </div>
  )
}
