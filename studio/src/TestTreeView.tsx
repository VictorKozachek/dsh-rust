import { useState } from 'react'
import type { TestNode } from './components/TestTree'

const STATUS_MARK: Record<string, string> = {
  passed: '✓',
  failed: '✕',
  running: '◌',
  skipped: '–',
}

export function countTestResults(nodes: TestNode[]): { passed: number; failed: number; running: number; skipped: number } {
  const totals = { passed: 0, failed: 0, running: 0, skipped: 0 }
  for (const node of nodes) {
    if (node.children?.length) {
      const nested = countTestResults(node.children)
      totals.passed += nested.passed
      totals.failed += nested.failed
      totals.running += nested.running
      totals.skipped += nested.skipped
    } else if (node.status === 'passed' || node.status === 'failed' || node.status === 'running' || node.status === 'skipped') {
      totals[node.status] += 1
    }
  }
  return totals
}

export function TestTreeView({ nodes, depth = 0 }: { nodes: TestNode[]; depth?: number }) {
  return (
    <div className="v3-test-tree">
      {nodes.map((node) => <TestRow key={`${depth}-${node.name}`} node={node} depth={depth} />)}
    </div>
  )
}

function TestRow({ node, depth }: { node: TestNode; depth: number }) {
  const [open, setOpen] = useState(true)
  const hasChildren = Boolean(node.children?.length)
  const status = node.status === 'passed' ? 'passed' : node.status === 'failed' ? 'failed' : node.status === 'running' ? 'running' : 'skipped'
  return (
    <div className="v3-test-node">
      <button
        type="button"
        className={`v3-test-row ${node.type === 'package' ? 'package' : 'test'} ${status}`}
        style={{ paddingLeft: 8 + depth * 20 }}
        aria-expanded={hasChildren ? open : undefined}
        onClick={() => { if (hasChildren) setOpen((value) => !value) }}
      >
        <span className="v3-test-caret">{hasChildren ? (open ? '▾' : '▸') : ''}</span>
        <span className={`v3-test-status ${status}`}>{STATUS_MARK[status] ?? '·'}</span>
        <span className="v3-test-name">{node.name}</span>
        {node.type && <span className="v3-test-type">{node.type}</span>}
        <span className="v3-test-duration">{node.duration ?? ''}</span>
      </button>
      {node.reason && <div className="v3-test-reason" style={{ paddingLeft: 34 + depth * 20 }}>{node.reason}</div>}
      {hasChildren && open && node.children && <TestTreeView nodes={node.children} depth={depth + 1} />}
    </div>
  )
}
