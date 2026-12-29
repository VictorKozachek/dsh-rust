export interface TestNode {
  name: string
  type?: string
  status: string
  duration?: string
  reason?: string
  children?: TestNode[]
}

function statusIcon(status: string): string {
  if (status === 'passed') return '✅'
  if (status === 'failed') return '❌'
  if (status === 'running') return '⏳'
  return '⏭'
}

export function TestTree({ nodes, depth = 0 }: { nodes: TestNode[]; depth?: number }) {
  return (
    <>
      {nodes.map((node) => (
        <div key={`${depth}-${node.name}`}>
          <div className={`test-node ${node.status}`} style={{ paddingLeft: 8 + depth * 16 }}>
            <span className="caret">{node.children?.length ? '▾' : ''}</span>
            <span className="icon">{statusIcon(node.status)}</span>
            <span className="name">{node.name}</span>
            <span className="duration">{node.duration || ''}</span>
          </div>
          {node.reason && <div className="fail-reason">{node.reason}</div>}
          {node.children?.length ? <TestTree nodes={node.children} depth={depth + 1} /> : null}
        </div>
      ))}
    </>
  )
}
