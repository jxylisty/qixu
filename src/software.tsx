import { useEffect, useMemo, useState } from 'react'
import {
  AppWindow,
  Activity,
  Cpu,
  AlertTriangle,
  ShieldCheck,
  Search,
  RefreshCw,
  FolderOpen,
  ExternalLink,
  ChevronRight,
  Package,
} from 'lucide-react'
import {
  api,
  count,
  date,
  Dialog,
  format,
  launch,
  type Notify,
  type SoftwareDetailData,
  type SoftwareOverview,
} from './core'
import { StatusIcon } from './icons'

type Props = {
  version: number
  go: (path: string) => void
  notify: Notify
  bumpVersion: () => void
}

const roleLabels: Record<string, string> = {
  install_dir: '安装目录',
  config: '用户配置',
  cache: '缓存目录',
  logs: '日志目录',
  user_data: '用户数据',
  runtime: '运行/启动/服务',
  leftover: '疑似残留',
}

const fpTypeLabels: Record<string, string> = {
  filesystem: '文件系统',
  process: '运行进程',
  startup: '自启动项',
  service: 'Windows 服务',
  shortcut: '快捷方式',
}

export default function SoftwareArchaeology({ version, go, notify, bumpVersion }: Props) {
  const [data, setData] = useState<SoftwareOverview>()
  const [loading, setLoading] = useState(false)
  const [scanning, setScanning] = useState(false)
  const [tab, setTab] = useState<'installed' | 'leftovers'>('installed')
  const [search, setSearch] = useState('')
  const [filter, setFilter] = useState<'all' | 'running' | 'startup' | 'service' | 'cache'>('all')
  const [selectedId, setSelectedId] = useState('')
  const [detail, setDetail] = useState<SoftwareDetailData | null>(null)
  const [detailLoading, setDetailLoading] = useState(false)

  useEffect(() => {
    let valid = true
    setLoading(true)
    api<SoftwareOverview>('software_overview')
      .then((res) => {
        if (valid) setData(res)
      })
      .catch((e) => {
        if (valid) notify(String(e))
      })
      .finally(() => {
        if (valid) setLoading(false)
      })
    return () => {
      valid = false
    }
  }, [version])

  useEffect(() => {
    if (!selectedId) {
      setDetail(null)
      return
    }
    let valid = true
    setDetailLoading(true)
    api<SoftwareDetailData>('software_detail', { assetId: selectedId })
      .then((res) => {
        if (valid) setDetail(res)
      })
      .catch((e) => {
        if (valid) {
          notify(String(e))
          setSelectedId('')
        }
      })
      .finally(() => {
        if (valid) setDetailLoading(false)
      })
    return () => {
      valid = false
    }
  }, [selectedId])

  async function runScan() {
    setScanning(true)
    try {
      const res = await api<SoftwareOverview>('software_scan')
      setData(res)
      bumpVersion()
      notify(`软件足迹扫描完成 · 识别 ${res.counts.installed} 款已安装软件`)
    } catch (e) {
      notify(String(e))
    } finally {
      setScanning(false)
    }
  }

  const filtered = useMemo(() => {
    if (!data) return []
    const q = search.trim().toLowerCase()
    return data.installed.filter((s) => {
      if (filter === 'running' && s.running_processes === 0) return false
      if (filter === 'startup' && s.startups === 0) return false
      if (filter === 'service' && s.services === 0) return false
      if (filter === 'cache' && s.reclaimable_bytes <= 0) return false
      if (q) {
        const hay = `${s.name} ${s.publisher} ${s.install_dir || ''}`.toLowerCase()
        if (!hay.includes(q)) return false
      }
      return true
    })
  }, [data, search, filter])

  const st = data?.storage
  const totalSwBytes = st
    ? st.install_bytes + st.config_bytes + st.cache_bytes + st.log_bytes + st.user_data_bytes
    : 0

  return (
    <div className="archWrap">
      <div className="callout row archNotice">
        <ShieldCheck size={18} />
        <div className="space">
          <b>软件考古 · 完全只读采集</b>
          <p>
            仅只读读取 Uninstall 注册表、MSIX、运行进程、自启动、服务、快捷方式与 AppData/ProgramData 足迹；绝不修改注册表、不停止服务、不结束进程。
          </p>
        </div>
        <button className="primary" disabled={scanning} onClick={runScan}>
          <RefreshCw size={15} className={scanning ? 'spin' : ''} />
          {scanning ? '正在只读扫描…' : '扫描本机软件足迹'}
        </button>
      </div>

      {loading && !data ? (
        <div className="resultLoading row">
          <StatusIcon kind="loading" size={20} />
          <span>读取软件资产索引…</span>
        </div>
      ) : !data || (!data.counts.installed && !data.counts.leftovers) ? (
        <div className="welcome">
          <div className="badge">
            <AppWindow />
          </div>
          <h2>尚未建立软件资产关系图谱</h2>
          <p>点击上方「扫描本机软件足迹」，只读关联已安装软件、配置、缓存、日志、服务与疑似卸载残留。</p>
          <button className="primary" disabled={scanning} onClick={runScan}>
            <RefreshCw size={15} />
            立即扫描（只读）
          </button>
        </div>
      ) : (
        <>
          <div className="archKpis">
            <div className="archKpi">
              <span className="row">
                <AppWindow size={15} /> 已安装软件
              </span>
              <strong>{count(data.counts.installed)}</strong>
              <small>MSIX/AppX {data.counts.msix} · 上次 {date(data.last_scan, true)}</small>
            </div>
            <div className="archKpi">
              <span className="row">
                <Activity size={15} /> 活跃进程与启动
              </span>
              <strong>{count(data.counts.with_running_process)}</strong>
              <small>含自启动项 {data.counts.with_startup} 款</small>
            </div>
            <div className="archKpi">
              <span className="row">
                <Cpu size={15} /> 服务与空间占用
              </span>
              <strong>{format(totalSwBytes)}</strong>
              <small>关联服务 {data.counts.with_service} · 缓存/日志 {format(st!.cache_bytes + st!.log_bytes)}</small>
            </div>
            <div className="archKpi">
              <span className="row">
                <AlertTriangle size={15} /> 疑似卸载残留
              </span>
              <strong>{count(data.counts.leftovers)}</strong>
              <small>占用 {format(st!.leftover_bytes)} · 均需人工核实</small>
            </div>
          </div>

          <div className="archSubTabs row">
            <div className="tabs">
              <button className={tab === 'installed' ? 'chosen' : ''} onClick={() => setTab('installed')}>
                已安装软件足迹 ({data.counts.installed})
              </button>
              <button className={tab === 'leftovers' ? 'chosen' : ''} onClick={() => setTab('leftovers')}>
                疑似卸载残留 ({data.counts.leftovers})
              </button>
            </div>
          </div>

          {tab === 'installed' ? (
            <div className="archListWrap">
              <div className="archFilterBar row">
                <div className="archSearch row">
                  <Search size={14} />
                  <input
                    value={search}
                    onChange={(e) => setSearch(e.target.value)}
                    placeholder="搜索软件名称、发布商或安装路径…"
                  />
                </div>
                <span className="space" />
                <select aria-label="软件过滤" value={filter} onChange={(e) => setFilter(e.target.value as typeof filter)}>
                  <option value="all">全部软件</option>
                  <option value="running">当前有进程运行</option>
                  <option value="startup">配置了开机启动</option>
                  <option value="service">注册了系统服务</option>
                  <option value="cache">含可回收缓存/日志</option>
                </select>
              </div>
              <div className="archScroll">
                {filtered.map((s) => (
                  <div className="archRow row" key={s.id} onClick={() => setSelectedId(s.id)}>
                    <Package size={18} className="archIconMuted" />
                    <div className="space archMain">
                      <div className="row archTitleLine">
                        <b>{s.name}</b>
                        {s.version && <span className="tag">{s.version}</span>}
                        <span className="tag">{s.install_source}</span>
                        {s.running_processes > 0 && <span className="tag conf-high">运行中 {s.running_processes}</span>}
                        {s.startups > 0 && <span className="tag">自启动 {s.startups}</span>}
                        {s.services > 0 && <span className="tag">服务 {s.services}</span>}
                      </div>
                      <small className="ellipsis select" title={s.install_dir || ''}>
                        {s.publisher ? `${s.publisher} · ` : ''}
                        {s.install_dir || '未记录显式安装目录'}
                      </small>
                    </div>
                    <div className="archMetaCol">
                      <b>{format(s.total_bytes)}</b>
                      {s.reclaimable_bytes > 0 && <small>可回收缓存 {format(s.reclaimable_bytes)}</small>}
                    </div>
                    {s.install_dir && (
                      <button
                        className="icon"
                        title="在栖序中打开"
                        onClick={(e) => {
                          e.stopPropagation()
                          go(s.install_dir!)
                        }}
                      >
                        <ExternalLink size={15} />
                      </button>
                    )}
                    <ChevronRight size={15} className="archChevron" />
                  </div>
                ))}
              </div>
            </div>
          ) : (
            <div className="archScroll">
              {!data.leftovers.length ? (
                <p className="archEmpty">未发现符合多信号条件的疑似卸载残留目录。</p>
              ) : (
                data.leftovers.map((l) => (
                  <div className="archRow row" key={l.id}>
                    <AlertTriangle size={18} className="archIconMuted" />
                    <div className="space archMain">
                      <div className="row archTitleLine">
                        <b>{l.name}</b>
                        <span className="tag guess">低置信度线索 · 不可直接视为垃圾</span>
                      </div>
                      <small className="ellipsis select">{l.path}</small>
                      <small className="archEvidence">{l.evidence}</small>
                    </div>
                    <div className="archMetaCol">
                      <b>{format(l.bytes)}</b>
                      <small>{count(l.file_count)} 文件</small>
                    </div>
                    {l.path && (
                      <>
                        <button className="icon" title="在栖序中打开" onClick={() => go(l.path!)}>
                          <ExternalLink size={15} />
                        </button>
                        <button className="icon" title="定位" onClick={() => launch(l.path!, true, notify)}>
                          <FolderOpen size={15} />
                        </button>
                      </>
                    )}
                  </div>
                ))
              )}
            </div>
          )}
        </>
      )}

      {selectedId && (
        <Dialog
          title={detail ? `软件数字足迹 · ${detail.software.name}` : '正在加载软件足迹…'}
          close={() => setSelectedId('')}
        >
          {detailLoading || !detail ? (
            <div className="resultLoading row">
              <StatusIcon kind="loading" size={20} />
              <span>关联足迹与项目…</span>
            </div>
          ) : (
            <div className="archDetail">
              <div className="archDetailSection">
                <h4>登记信息与证据</h4>
                <div className="archKv">
                  <span>发布商/版本</span>
                  <span>
                    {detail.software.publisher || '未知'} · {detail.software.version || '—'}
                  </span>
                  <span>安装目录</span>
                  <code className="select">{detail.software.install_dir || '—'}</code>
                  <span>来源证据</span>
                  <span>{detail.software.evidence.join('；')}</span>
                </div>
              </div>

              {detail.related_projects.length > 0 && (
                <div className="archDetailSection">
                  <h4>关联开发项目 ({detail.related_projects.length})</h4>
                  {detail.related_projects.map((rp) => (
                    <div className="archRelRow row" key={rp.asset_id}>
                      <span className="tag">{rp.tech}</span>
                      <b>{rp.name}</b>
                      <small className="archEvidence">{rp.evidence}</small>
                    </div>
                  ))}
                </div>
              )}

              <div className="archDetailSection">
                <h4>本机数字足迹 ({detail.footprints.length})</h4>
                <div className="archDetailArtifacts">
                  {detail.footprints.map((f) => (
                    <div className="archArtRow row" key={f.id}>
                      <div className="space">
                        <div className="row archTitleLine">
                          <b>{f.name}</b>
                          <span className="tag">{roleLabels[f.role] || f.role}</span>
                          <span className="tag">{fpTypeLabels[f.footprint_type] || f.footprint_type}</span>
                          {f.needs_review && <span className="tag guess">低置信度·待确认</span>}
                        </div>
                        <small className="ellipsis select">{f.locator}</small>
                        <small className="archEvidence">{f.evidence}</small>
                      </div>
                      <div className="archMetaCol">
                        <b>{f.bytes > 0 ? format(f.bytes) : '—'}</b>
                        {f.file_count > 0 && <small>{count(f.file_count)} 文件</small>}
                      </div>
                    </div>
                  ))}
                </div>
              </div>
            </div>
          )}
        </Dialog>
      )}
    </div>
  )
}
