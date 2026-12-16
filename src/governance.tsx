import { useEffect, useMemo, useState } from 'react'
import {
  ShieldCheck,
  ArchiveRestore,
  FolderOpen,
  AlertTriangle,
  CheckSquare,
  Save,
  RotateCcw,
} from 'lucide-react'
import {
  api,
  date,
  Dialog,
  format,
  launch,
  type GovernanceActionItem,
  type GovernanceHistoryData,
  type GovernancePreviewData,
  type Notify,
} from './core'
import { StatusIcon } from './icons'

type Props = {
  root: string
  version: number
  go: (path: string) => void
  notify: Notify
  bumpVersion: () => void
}

const riskMeta: Record<string, [string, string]> = {
  low: ['低风险', 'conf-high'],
  medium: ['中风险·需核实', 'conf-med'],
  high: ['高风险/线索', 'conf-low'],
}

export default function GovernanceCenter({ root, version, go, notify, bumpVersion }: Props) {
  const [tab, setTab] = useState<'plan' | 'history'>('plan')
  const [preview, setPreview] = useState<GovernancePreviewData>()
  const [savedActions, setSavedActions] = useState<GovernanceActionItem[] | null>(null)
  const [historyData, setHistoryData] = useState<GovernanceHistoryData>()
  const [riskFilter, setRiskFilter] = useState<'all' | 'low' | 'medium' | 'high'>('all')
  const [selectedIds, setSelectedIds] = useState<number[]>([])
  const [confirmOpen, setConfirmOpen] = useState(false)
  const [ackChecked, setAckChecked] = useState(false)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    let valid = true
    setSavedActions(null)
    setSelectedIds([])
    api<GovernancePreviewData>('governance_preview', { root })
      .then((res) => {
        if (valid) setPreview(res)
      })
      .catch((e) => {
        if (valid) notify(String(e))
      })
    api<GovernanceHistoryData>('governance_history')
      .then((res) => {
        if (valid) setHistoryData(res)
      })
      .catch(() => {})
    return () => {
      valid = false
    }
  }, [root, version])

  const activeList = savedActions ?? preview?.actions ?? []
  const filtered = useMemo(() => {
    if (riskFilter === 'all') return activeList
    return activeList.filter((a) => a.risk_level === riskFilter)
  }, [activeList, riskFilter])

  async function saveCurrentPlan() {
    setBusy(true)
    try {
      const res = await api<{ actions: GovernanceActionItem[] }>('governance_save_plan', {
        root,
        title: null,
      })
      setSavedActions(res.actions)
      setSelectedIds([])
      const hist = await api<GovernanceHistoryData>('governance_history')
      setHistoryData(hist)
      notify(`已保存治理计划（共 ${res.actions.length} 项），可勾选可隔离项进入隔离预览`)
    } catch (e) {
      notify(String(e))
    } finally {
      setBusy(false)
    }
  }

  function toggleId(id: number) {
    setSelectedIds((prev) => (prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]))
  }

  const chosenItems = useMemo(
    () => activeList.filter((a) => a.id !== undefined && selectedIds.includes(a.id)),
    [activeList, selectedIds],
  )
  const chosenBytes = chosenItems.reduce((acc, it) => acc + it.bytes, 0)

  async function executeSelected() {
    if (!ackChecked || !selectedIds.length) return
    setBusy(true)
    try {
      const res = await api<{ executed: number }>('governance_execute_quarantine', {
        actionIds: selectedIds,
        confirmToken: 'CONFIRM_QUARANTINE',
      })
      setConfirmOpen(false)
      setAckChecked(false)
      setSelectedIds([])
      setSavedActions(null)
      bumpVersion()
      const hist = await api<GovernanceHistoryData>('governance_history')
      setHistoryData(hist)
      notify(`已安全移入栖序隔离区 ${res.executed} 项，可随时在「隔离区与恢复记录」一键还原`)
      setTab('history')
    } catch (e) {
      notify(String(e))
    } finally {
      setBusy(false)
    }
  }

  async function restoreAction(actionId: number) {
    setBusy(true)
    try {
      await api('governance_restore_quarantine', { actionId })
      bumpVersion()
      const hist = await api<GovernanceHistoryData>('governance_history')
      setHistoryData(hist)
      notify('已还原到原始位置')
    } catch (e) {
      notify(String(e))
    } finally {
      setBusy(false)
    }
  }

  const quarantinedCount =
    historyData?.actions.filter((a) => a.status === 'quarantined').length || 0

  return (
    <div className="archWrap">
      <div className="callout row archNotice">
        <ShieldCheck size={18} />
        <div className="space">
          <b>智能资产治理 · 先解释、后确认、可逆隔离</b>
          <p>
            默认只读分析，每条建议均标明「确定事实 / 启发式推测」、置信度与风险等级。执行隔离前必须保存计划并经您二次勾选确认，且随时可无损还原。
          </p>
        </div>
      </div>

      <div className="archSubTabs row">
        <div className="tabs">
          <button className={tab === 'plan' ? 'chosen' : ''} onClick={() => setTab('plan')}>
            治理建议与计划 ({activeList.length})
          </button>
          <button className={tab === 'history' ? 'chosen' : ''} onClick={() => setTab('history')}>
            隔离区与恢复记录 ({quarantinedCount} 已隔离)
          </button>
        </div>
      </div>

      {tab === 'plan' ? (
        !preview ? (
          <div className="resultLoading row">
            <StatusIcon kind="loading" size={20} />
            <span>正在综合项目、软件与重复索引生成治理方案…</span>
          </div>
        ) : (
          <>
            <div className="archKpis">
              <div className="archKpi">
                <span>低风险可再生</span>
                <strong>{format(preview.summary.low_risk_bytes)}</strong>
                <small>高置信度依赖/编译缓存</small>
              </div>
              <div className="archKpi">
                <span>中风险需核实</span>
                <strong>{format(preview.summary.medium_risk_bytes)}</strong>
                <small>dist / build / 重复文件 / 软件缓存</small>
              </div>
              <div className="archKpi">
                <span>低置信度线索</span>
                <strong>{format(preview.summary.high_risk_bytes)}</strong>
                <small>仅人工核实，禁止自动隔离</small>
              </div>
              <div className="archKpi">
                <span>可隔离候选数</span>
                <strong>{preview.summary.quarantinable_count}</strong>
                <small>{savedActions ? '已锁定计划，可勾选隔离' : '保存计划后可勾选隔离'}</small>
              </div>
            </div>

            <div className="archFilterBar row">
              <div className="row" style={{ gap: 6 }}>
                {(
                  [
                    ['all', '全部'],
                    ['low', '低风险'],
                    ['medium', '中风险'],
                    ['high', '高风险/线索'],
                  ] as const
                ).map(([k, label]) => (
                  <button
                    key={k}
                    className={'topoTierBtn ' + (riskFilter === k ? 'on' : '')}
                    onClick={() => setRiskFilter(k)}
                  >
                    {label}
                  </button>
                ))}
              </div>
              <span className="space" />
              {!savedActions ? (
                <button className="primary" disabled={busy || !activeList.length} onClick={saveCurrentPlan}>
                  <Save size={15} />
                  保存当前为治理计划
                </button>
              ) : (
                <button
                  className="primary"
                  disabled={busy || !selectedIds.length}
                  onClick={() => {
                    setAckChecked(false)
                    setConfirmOpen(true)
                  }}
                >
                  <CheckSquare size={15} />
                  隔离已选 ({selectedIds.length} · {format(chosenBytes)})
                </button>
              )}
            </div>

            {!filtered.length ? (
              <p className="archEmpty">当前筛选条件下没有可展示的治理建议。</p>
            ) : (
              <div className="archScroll">
                {filtered.map((a, idx) => {
                  const canSelect =
                    savedActions !== null &&
                    a.id !== undefined &&
                    a.action_kind === 'quarantine' &&
                    a.risk_level !== 'high' &&
                    a.status === 'proposed'
                  const [rText, rCls] = riskMeta[a.risk_level] || ['待确认', 'conf-low']
                  return (
                    <div className="archRow row" key={a.id ?? `${a.target_path}-${idx}`}>
                      {savedActions && (
                        <input
                          type="checkbox"
                          disabled={!canSelect}
                          checked={a.id !== undefined && selectedIds.includes(a.id)}
                          onChange={() => a.id !== undefined && toggleId(a.id)}
                          title={canSelect ? '勾选以加入本次隔离' : '该项仅支持人工核实，不可自动隔离'}
                        />
                      )}
                      <div className="space archMain">
                        <div className="row archTitleLine">
                          <b>{a.name || a.target_path}</b>
                          <span className={'tag ' + rCls}>{rText}</span>
                          <span className={'tag ' + (a.fact_type === 'heuristic' ? 'guess' : '')}>
                            {a.fact_type === 'heuristic' ? '启发式推测' : '确定事实'}
                          </span>
                          <span className="tag">
                            {a.action_kind === 'quarantine' ? '可逆隔离' : '仅人工核实'}
                          </span>
                        </div>
                        <small className="ellipsis select" title={a.target_path}>
                          {a.target_path}
                        </small>
                        <small className="archEvidence">{a.evidence}</small>
                      </div>
                      <div className="archMetaCol">
                        <b>{format(a.bytes)}</b>
                        <small>置信度: {a.confidence}</small>
                      </div>
                      <button
                        className="icon"
                        title="在资源管理器中定位"
                        onClick={() => launch(a.target_path, true, notify)}
                      >
                        <FolderOpen size={15} />
                      </button>
                    </div>
                  )
                })}
              </div>
            )}
          </>
        )
      ) : (
        <div className="archScroll">
          {!historyData?.actions.length ? (
            <p className="archEmpty">尚无隔离或已保存的操作记录。</p>
          ) : (
            historyData.actions
              .filter((a) => a.status === 'quarantined' || a.status === 'restored')
              .map((a) => (
                <div className="archRow row" key={a.id}>
                  <ArchiveRestore size={18} className="archIconMuted" />
                  <div className="space archMain">
                    <div className="row archTitleLine">
                      <b>{a.target_path}</b>
                      <span className={'tag ' + (a.status === 'quarantined' ? 'guess' : 'conf-high')}>
                        {a.status === 'quarantined' ? '已隔离（可还原）' : '已还原'}
                      </span>
                    </div>
                    <small className="archEvidence">
                      {a.quarantine_path ? `隔离位置: ${a.quarantine_path}` : a.evidence}
                    </small>
                    {a.executed_at && <small>隔离时间: {date(a.executed_at)}</small>}
                  </div>
                  <div className="archMetaCol">
                    <b>{format(a.bytes)}</b>
                  </div>
                  {a.status === 'quarantined' && a.id !== undefined && (
                    <button
                      className="outline"
                      disabled={busy}
                      onClick={() => restoreAction(a.id!)}
                    >
                      <RotateCcw size={14} /> 还原
                    </button>
                  )}
                </div>
              ))
          )}
        </div>
      )}

      {confirmOpen && (
        <Dialog title="确认移入栖序隔离区" close={() => setConfirmOpen(false)}>
          <div className="warning row">
            <AlertTriangle size={16} />
            <span>
              即将把 {chosenItems.length} 个目录/文件（共 {format(chosenBytes)}）移动至栖序隔离区。不会永久删除，可随时一键还原。
            </span>
          </div>
          <div className="conflictList">
            {chosenItems.map((it) => (
              <div className="row" key={it.id}>
                <small className="ellipsis space select">{it.target_path}</small>
                <b>{format(it.bytes)}</b>
              </div>
            ))}
          </div>
          <label>
            <input
              type="checkbox"
              checked={ackChecked}
              onChange={(e) => setAckChecked(e.target.checked)}
            />
            我已核实上述路径，确认移入栖序隔离区（可随时还原）
          </label>
          <div className="row end">
            <button className="outline" onClick={() => setConfirmOpen(false)}>
              取消
            </button>
            <button className="primary" disabled={!ackChecked || busy} onClick={executeSelected}>
              确认隔离
            </button>
          </div>
        </Dialog>
      )}
    </div>
  )
}
