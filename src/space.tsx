import { useEffect, useState } from 'react'
import { TrendingUp, HardDrive, Copy, Sparkles, FolderOpen, ExternalLink } from 'lucide-react'
import { api, count, date, format, launch, type Notify, type SpaceValueReport } from './core'
import { StatusIcon } from './icons'

type Props = {
  root: string
  version: number
  go: (path: string) => void
  notify: Notify
}

export default function SpaceValueView({ root, version, go, notify }: Props) {
  const [data, setData] = useState<SpaceValueReport>()
  const [error, setError] = useState('')

  useEffect(() => {
    let valid = true
    setError('')
    api<SpaceValueReport>('space_value_report', { root })
      .then((res) => {
        if (valid) setData(res)
      })
      .catch((e) => {
        if (valid) setError(String(e))
      })
    return () => {
      valid = false
    }
  }, [root, version])

  if (error) {
    return (
      <div className="errorBanner row">
        <StatusIcon kind="error" size={16} />
        <span>{error}</span>
      </div>
    )
  }
  if (!data) {
    return (
      <div className="resultLoading row">
        <StatusIcon kind="loading" size={20} />
        <span>正在计算空间价值分布与快照趋势…</span>
      </div>
    )
  }

  const b = data.buckets
  const total = b.total_evaluated || 1
  const segments: [string, number, string][] = [
    ['核心与不可替代数据', b.core_irreplaceable, '#147e69'],
    ['高可再生开发产物', b.regenerable_dev, '#2c6eb5'],
    ['需谨慎确认缓存/构建', b.caution_review, '#c85a32'],
    ['可核实重复内容', b.duplicates, '#9a6b14'],
    ['无归属与疑似残留', b.unassigned_leftover, '#b84b44'],
  ]

  return (
    <div className="archWrap">
      <div className="archKpis">
        <div className="archKpi">
          <span className="row">
            <HardDrive size={15} /> 已评估总空间
          </span>
          <strong>{format(b.total_evaluated)}</strong>
          <small>核心数据 {format(b.core_irreplaceable)}</small>
        </div>
        <div className="archKpi">
          <span className="row">
            <Sparkles size={15} /> 高可再生开发产物
          </span>
          <strong>{format(b.regenerable_dev)}</strong>
          <small>node_modules / target / .venv 等</small>
        </div>
        <div className="archKpi">
          <span className="row">
            <Copy size={15} /> 重复与谨慎可回收
          </span>
          <strong>{format(b.duplicates + b.caution_review)}</strong>
          <small>重复 {format(b.duplicates)} · 缓存/构建 {format(b.caution_review)}</small>
        </div>
        <div className="archKpi">
          <span className="row">
            <TrendingUp size={15} /> 近期增长项
          </span>
          <strong>{count(data.growing_items.length)}</strong>
          <small>已记录 {data.snapshots.length} 次历史快照</small>
        </div>
      </div>

      <div className="archPanel">
        <h3>空间价值分层构成（无重复计算）</h3>
        <div className="archBar large">
          {segments
            .filter(([, v]) => v > 0)
            .map(([label, v, color]) => (
              <span
                key={label}
                className="archSeg"
                style={{ width: Math.max(2, (v / total) * 100) + '%', background: color }}
                title={`${label}: ${format(v)}`}
              />
            ))}
        </div>
        <div className="archLegend">
          {segments.map(([label, v, color]) => (
            <span key={label} className="row">
              <i style={{ background: color }} />
              <span>{label}</span>
              <b>{format(v)}</b>
            </span>
          ))}
        </div>
      </div>

      <div className="archGrid">
        <div className="archPanel">
          <h3>空间增长追踪（对比上次扫描快照）</h3>
          {!data.growing_items.length ? (
            <p className="archEmpty">同一目录完成至少两次扫描后，将自动展示空间异常增长项。</p>
          ) : (
            <div className="archScroll" style={{ maxHeight: 280 }}>
              {data.growing_items.map((g) => (
                <div className="archRow row" key={g.path} onClick={() => go(g.path)}>
                  <TrendingUp size={16} className="archIconMuted" />
                  <div className="space archMain">
                    <b>{g.name || g.path}</b>
                    <small className="ellipsis select">{g.path}</small>
                  </div>
                  <div className="archMetaCol">
                    <b style={{ color: 'var(--warn)' }}>+{format(g.delta_bytes)}</b>
                    <small>
                      +{g.growth_pct}% · 现 {format(g.current_bytes)}
                    </small>
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>

        <div className="archPanel">
          <h3>历史扫描快照 ({data.snapshots.length})</h3>
          {!data.snapshots.length ? (
            <p className="archEmpty">暂无快照记录。</p>
          ) : (
            <div className="archScroll" style={{ maxHeight: 280 }}>
              {data.snapshots.map((s) => (
                <div className="archRow row" key={s.id}>
                  <div className="space archMain">
                    <b>{s.scope}</b>
                    <small>
                      {date(s.captured_at)} · {count(s.file_count)} 文件 · {s.project_count} 项目
                    </small>
                  </div>
                  <div className="archMetaCol">
                    <b>{format(s.total_bytes)}</b>
                    {s.delta_bytes !== 0 && (
                      <small>
                        {s.delta_bytes > 0 ? '+' : '-'}
                        {format(Math.abs(s.delta_bytes))}
                      </small>
                    )}
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>

      <div className="archPanel">
        <h3>空间占用语义归因排行</h3>
        {!data.consumers.length ? (
          <p className="archEmpty">暂无项目或软件占用记录。</p>
        ) : (
          <div className="archScroll" style={{ maxHeight: 340 }}>
            {data.consumers.map((c) => (
              <div className="archRow row" key={c.asset_id + c.path}>
                <div className="space archMain">
                  <div className="row archTitleLine">
                    <b>{c.name}</b>
                    <span className="tag">{c.kind === 'project' ? '开发项目' : c.kind === 'software' ? '已安装软件' : '疑似残留'}</span>
                  </div>
                  <small className="archEvidence">{c.why_it_exists}</small>
                  {c.path && <small className="ellipsis select">{c.path}</small>}
                </div>
                <div className="archMetaCol">
                  <b>{format(c.total_bytes)}</b>
                  {c.reclaimable_bytes > 0 && <small>可再生 {format(c.reclaimable_bytes)}</small>}
                </div>
                {c.path && (
                  <>
                    <button className="icon" title="打开目录" onClick={() => go(c.path)}>
                      <ExternalLink size={15} />
                    </button>
                    <button className="icon" title="定位" onClick={() => launch(c.path, true, notify)}>
                      <FolderOpen size={15} />
                    </button>
                  </>
                )}
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  )
}
