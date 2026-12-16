import { useEffect, useMemo, useState } from 'react'
import { Network, ExternalLink, FolderOpen } from 'lucide-react'
import {
  api,
  format,
  launch,
  type Notify,
  type TopologyGraphData,
  type TopologyNode,
} from './core'
import { StatusIcon } from './icons'

type Props = {
  root: string
  version: number
  go: (path: string) => void
  notify: Notify
}

const tierInfo: Record<number, [string, string]> = {
  1: ['软件与运行环境', '#624ce0'],
  2: ['开发项目实体', '#0d6856'],
  3: ['目录足迹与产物', '#2563be'],
  4: ['备份与疑似残留', '#9a5607'],
}

const edgeLabels: Record<string, string> = {
  uses_runtime: '依赖运行时',
  parent_of: '包含子项目',
  same_identity: '同源多路径',
  owns_footprint: '拥有足迹',
  backup_of: '关联备份',
  leftover_of: '疑似残留',
}

export default function AssetTopology({ root, version, go, notify }: Props) {
  const [data, setData] = useState<TopologyGraphData>()
  const [error, setError] = useState('')
  const [selectedId, setSelectedId] = useState<string>('')
  const [tierFilter, setTierFilter] = useState<number[]>([1, 2, 3, 4])

  useEffect(() => {
    let valid = true
    setError('')
    api<TopologyGraphData>('topology_graph', { root })
      .then((res) => {
        if (valid) {
          setData(res)
          setSelectedId('')
        }
      })
      .catch((e) => {
        if (valid) setError(String(e))
      })
    return () => {
      valid = false
    }
  }, [root, version])

  const layout = useMemo(() => {
    if (!data) return null
    const visibleNodes = data.nodes.filter((n) => tierFilter.includes(n.tier))
    const visibleSet = new Set(visibleNodes.map((n) => n.id))
    const visibleEdges = data.edges.filter((e) => visibleSet.has(e.from) && visibleSet.has(e.to))

    const tiers: Record<number, TopologyNode[]> = { 1: [], 2: [], 3: [], 4: [] }
    for (const n of visibleNodes) tiers[n.tier].push(n)

    const colWidth = 230
    const rowHeight = 64
    const padX = 28
    const padY = 50
    const maxRows = Math.max(1, ...Object.values(tiers).map((l) => l.length))
    const width = Math.max(920, padX * 2 + 4 * colWidth)
    const height = Math.max(360, padY + maxRows * rowHeight + 24)

    const pos = new Map<string, { x: number; y: number; node: TopologyNode }>()
    for (const t of [1, 2, 3, 4]) {
      const list = tiers[t]
      const x = padX + (t - 1) * colWidth + 14
      list.forEach((node, idx) => {
        pos.set(node.id, { x, y: padY + idx * rowHeight, node })
      })
    }

    return { visibleNodes, visibleEdges, pos, width, height }
  }, [data, tierFilter])

  if (error) {
    return (
      <div className="errorBanner row">
        <StatusIcon kind="error" size={16} />
        <span>{error}</span>
      </div>
    )
  }
  if (!data || !layout) {
    return (
      <div className="resultLoading row">
        <StatusIcon kind="loading" size={20} />
        <span>正在构建数字资产拓扑图…</span>
      </div>
    )
  }

  const selectedNode = layout.pos.get(selectedId)?.node
  const relatedEdges = selectedId
    ? layout.visibleEdges.filter((e) => e.from === selectedId || e.to === selectedId)
    : []
  const connectedIds = new Set<string>([
    ...(selectedId ? [selectedId] : []),
    ...relatedEdges.flatMap((e) => [e.from, e.to]),
  ])

  function toggleTier(t: number) {
    setTierFilter((prev) => (prev.includes(t) ? prev.filter((x) => x !== t) : [...prev, t].sort()))
  }

  return (
    <div className="archWrap">
      <div className="callout row archNotice">
        <Network size={18} />
        <div className="space">
          <b>数字资产拓扑 · 4 层关联网络（Smartscape 视图）</b>
          <p>
            点击任意节点可高亮其上下游关系边并查看确定性证据。当前展示 {data.stats.total_nodes} 个核心节点、
            {data.stats.total_edges} 条关系。
          </p>
        </div>
        <div className="row" style={{ gap: 6 }}>
          {[1, 2, 3, 4].map((t) => (
            <button
              key={t}
              className={'topoTierBtn ' + (tierFilter.includes(t) ? 'on' : '')}
              onClick={() => toggleTier(t)}
            >
              <i style={{ background: tierInfo[t][1] }} />
              {tierInfo[t][0]}
            </button>
          ))}
        </div>
      </div>

      {!layout.visibleNodes.length ? (
        <p className="archEmpty">当前范围暂无可展示的资产拓扑节点，请先扫描项目目录或本机软件足迹。</p>
      ) : (
        <div className="topoCanvasWrap">
          <svg width={layout.width} height={layout.height} className="topoSvg">
            {[1, 2, 3, 4].map((t) => (
              <text
                key={t}
                x={28 + (t - 1) * 230 + 14}
                y={26}
                className="topoTierHeader"
              >
                {tierInfo[t][0]}
              </text>
            ))}

            {layout.visibleEdges.map((e, i) => {
              const a = layout.pos.get(e.from)
              const b = layout.pos.get(e.to)
              if (!a || !b) return null
              const x1 = a.x + 188
              const y1 = a.y + 24
              const x2 = b.x
              const y2 = b.y + 24
              const mx = (x1 + x2) / 2
              const isHot = !selectedId || e.from === selectedId || e.to === selectedId
              return (
                <path
                  key={`${e.from}-${e.to}-${e.edge_type}-${i}`}
                  d={`M ${x1} ${y1} C ${mx} ${y1}, ${mx} ${y2}, ${x2} ${y2}`}
                  className={'topoEdge ' + (selectedId && isHot ? 'hot' : selectedId ? 'dim' : '')}
                />
              )
            })}

            {Array.from(layout.pos.values()).map(({ x, y, node }) => {
              const color = tierInfo[node.tier][1]
              const isSelected = node.id === selectedId
              const isDim = !!selectedId && !connectedIds.has(node.id)
              return (
                <g
                  key={node.id}
                  transform={`translate(${x}, ${y})`}
                  className={'topoNode ' + (isSelected ? 'selected ' : '') + (isDim ? 'dim' : '')}
                  onClick={() => setSelectedId(isSelected ? '' : node.id)}
                >
                  <rect width={188} height={48} rx={8} />
                  <rect width={4} height={48} rx={2} fill={color} />
                  <text x={12} y={19} className="topoTitle">
                    {node.label.length > 20 ? node.label.slice(0, 19) + '…' : node.label}
                  </text>
                  <text x={12} y={37} className="topoSub">
                    {(node.sublabel.length > 16 ? node.sublabel.slice(0, 15) + '…' : node.sublabel) +
                      (node.bytes > 0 ? ' · ' + format(node.bytes) : '')}
                  </text>
                </g>
              )
            })}
          </svg>
        </div>
      )}

      {selectedNode && (
        <div className="archPanel">
          <div className="row">
            <span className="tag">{tierInfo[selectedNode.tier][0]}</span>
            <b style={{ fontSize: 14 }}>{selectedNode.label}</b>
            <span className="tag">{selectedNode.sublabel}</span>
            {selectedNode.bytes > 0 && <span className="tag">{format(selectedNode.bytes)}</span>}
            <span className="space" />
            {selectedNode.path && (
              <>
                <button className="outline" onClick={() => go(selectedNode.path!)}>
                  <ExternalLink size={14} /> 浏览目录
                </button>
                <button className="outline" onClick={() => launch(selectedNode.path!, true, notify)}>
                  <FolderOpen size={14} /> 定位
                </button>
              </>
            )}
          </div>
          {selectedNode.path && <small className="select">{selectedNode.path}</small>}
          {relatedEdges.length > 0 && (
            <div className="topoRelList">
              {relatedEdges.map((e, idx) => {
                const otherId = e.from === selectedNode.id ? e.to : e.from
                const other = layout.pos.get(otherId)?.node
                return (
                  <div className="row topoRelRow" key={idx}>
                    <span className="tag">{edgeLabels[e.edge_type] || e.edge_type}</span>
                    <b>{other?.label || otherId}</b>
                    <small className="archEvidence">{e.evidence}</small>
                  </div>
                )
              })}
            </div>
          )}
        </div>
      )}
    </div>
  )
}
