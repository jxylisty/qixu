import { useEffect, useState } from 'react'
import {
  FileDown,
  FolderOpen,
  RefreshCw,
  RotateCcw,
  ShieldAlert,
  ShieldCheck,
} from 'lucide-react'
import { api, Dialog, type IntegrationStatus, type Notify } from './core'
import { StatusIcon } from './icons'

const modeLabels: Record<
  IntegrationStatus['overall_mode'],
  { title: string; hint: string; kind: 'info' | 'success' | 'warning' | 'error' }
> = {
  normal: {
    title: '普通模式 · 未接管系统入口',
    hint: '当前未修改 Windows 默认资源管理器行为，栖序作为独立应用运行。',
    kind: 'info',
  },
  partial_takeover: {
    title: '部分接管 · 已启用选定入口',
    hint: '已根据你的开关写入当前用户（HKCU）配置，可随时独立关闭或一键恢复。',
    kind: 'success',
  },
  full_takeover: {
    title: '完整入口接管（实验性）',
    hint: 'Win + E、文件夹与磁盘打开均已路由至栖序，主程序缺失时回退原生资源管理器。',
    kind: 'success',
  },
  degraded: {
    title: '接管状态降级 · 需要检查',
    hint: '检测到实际注册表与备份账本不一致（可能因 Windows 更新或移动目录导致）。',
    kind: 'warning',
  },
  conflict: {
    title: '检测到外部修改冲突',
    hint: '部分注册表项包含非栖序配置，栖序已自动保护原设置，不会盲目覆盖。',
    kind: 'error',
  },
}

const statePills: Record<string, { text: string; cls: string }> = {
  off: { text: '未启用', cls: 'pill-off' },
  active: { text: '已生效', cls: 'pill-ok' },
  drifted: { text: '已偏离', cls: 'pill-warn' },
  external_conflict: { text: '外部冲突', cls: 'pill-err' },
}

function fmtUnix(secs: number) {
  if (!secs) return '尚无记录'
  const d = new Date(secs * 1000)
  const pad = (n: number) => String(n).padStart(2, '0')
  return `${d.getFullYear()}/${pad(d.getMonth() + 1)}/${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`
}

export default function IntegrationSettings({
  notify,
  refreshSignal = 0,
}: {
  notify: Notify
  refreshSignal?: number
}) {
  const [status, setStatus] = useState<IntegrationStatus>()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [confirmRestore, setConfirmRestore] = useState(false)

  function loadStatus() {
    setError('')
    api<IntegrationStatus>('integration_status')
      .then(setStatus)
      .catch((e) => setError(String(e)))
  }

  useEffect(() => {
    loadStatus()
  }, [refreshSignal])

  async function toggle(feature: string, enabled: boolean) {
    if (busy) return
    setBusy(true)
    try {
      const next = await api<IntegrationStatus>('integration_toggle', {
        feature,
        enabled,
        force: false,
      })
      setStatus(next)
      const state = next[feature as keyof IntegrationStatus]
      notify(!enabled && typeof state === 'object' && state && 'tracked_in_ledger' in state && state.tracked_in_ledger
        ? '检测到外部修改，已跳过冲突项并保留备份' : '已更新系统集成配置')
    } catch (e) {
      notify(String(e))
      loadStatus()
    } finally {
      setBusy(false)
    }
  }

  async function restoreAll() {
    if (busy) return
    setBusy(true)
    try {
      const res = await api<{ status: IntegrationStatus }>('integration_restore_all', {
        force: false,
      })
      setStatus(res.status)
      setConfirmRestore(false)
      notify(res.status.backup.tracked_entries ? '部分入口存在冲突，已保留对应备份，请查看状态' : '已按备份账本恢复受管配置')
    } catch (e) {
      notify(String(e))
    } finally {
      setBusy(false)
    }
  }

  async function exportReg() {
    try {
      const saved = await api<string | null>('integration_export_restore')
      if (saved) notify('已导出恢复脚本：' + saved)
    } catch (e) {
      notify(String(e))
    }
  }

  if (error) {
    return (
      <div className="errorBanner row">
        <StatusIcon kind="error" size={16} />
        <span>读取系统集成状态失败：{error}</span>
      </div>
    )
  }

  if (!status) {
    return (
      <div className="resultLoading row">
        <StatusIcon kind="loading" size={20} />
        <span>正在读取 Windows HKCU 实时配置…</span>
      </div>
    )
  }

  const hero = modeLabels[status.overall_mode]
  const takeoverRows = [
    {
      item: status.win_e,
      hint: '通过 HKCU Shell CLSID 路由 Win + E 至 qixu-launcher.exe（无需管理员权限，主程序缺失时回退 Explorer）。',
    },
    {
      item: status.folder_open,
      hint: '接管常规物理文件夹打开请求；控制面板、回收站及虚拟命名空间自动透传原生资源管理器。',
    },
    {
      item: status.drive_open,
      hint: '接管本地磁盘根目录（如 C:\\、D:\\）的默认打开动作。',
    },
    {
      item: status.context_menu,
      hint: '在文件夹、目录空白处与磁盘右键菜单添加「使用栖序打开」（HKCU 静态命令，Win11 位于“显示更多选项”）。',
    },
  ]

  return (
    <>
      <div className={'integrationHero status ' + (hero.kind === 'error' ? 'failed' : hero.kind === 'warning' ? 'warn' : hero.kind === 'success' ? 'done' : 'running')}>
        <div className="row">
          <StatusIcon kind={hero.kind} size={20} />
          <div className="space">
            <b>{hero.title}</b>
            <p>{hero.hint}</p>
          </div>
          <button className="outline" onClick={loadStatus} disabled={busy} title="重新校验 Windows 实际注册表">
            <RefreshCw />
            实时刷新
          </button>
        </div>
      </div>

      {status.backup.path_drifted && (
        <div className="warning row">
          <StatusIcon kind="warning" size={16} />
          <span>
            检测到程序路径变化（账本记录为 {status.backup.recorded_launcher_path}），建议先恢复后再重新开启对应开关。
          </span>
        </div>
      )}

      {!status.binaries.launcher_available && (
        <div className="warning row">
          <StatusIcon kind="warning" size={16} />
          <span>
            未检测到同目录路由代理 qixu-launcher.exe。请编译并放置于 {status.binaries.launcher_exe} 后再开启接管开关。
          </span>
        </div>
      )}

      <div className="block">
        <h3>
          入口接管与右键菜单 <small>所有状态均直接读取 HKCU 实时注册表</small>
        </h3>
        {takeoverRows.map(({ item, hint }) => {
          const pill = statePills[item.state] || statePills.off
          return (
            <div className="setting row" key={item.id}>
              <div className="space">
                <div className="row" style={{ gap: 8 }}>
                  <b>{item.label}</b>
                  {item.experimental && <span className="expBadge">实验性</span>}
                  <span className={'statusPill ' + pill.cls}>{pill.text}</span>
                </div>
                <p>{hint}</p>
                {item.state !== 'off' && item.state !== 'active' && <p>{item.detail}</p>}
              </div>
              <button
                role="switch"
                aria-checked={item.enabled}
                disabled={busy}
                onClick={() => toggle(item.id, !item.enabled)}
                className={'toggle ' + (item.enabled ? 'yes' : '')}
              >
                <i />
              </button>
            </div>
          )
        })}
      </div>

      <div className="block">
        <h3>后台驻留与开机启动</h3>
        <div className="setting row">
          <div className="space">
            <b>系统托盘常驻</b>
            <p>在任务栏通知区域显示栖序托盘图标，支持快速唤醒主窗口、新建标签页与紧急恢复。</p>
          </div>
          <button
            role="switch"
            aria-checked={status.tray_enabled}
            disabled={busy}
            onClick={() => toggle('tray', !status.tray_enabled)}
            className={'toggle ' + (status.tray_enabled ? 'yes' : '')}
          >
            <i />
          </button>
        </div>

        <div className="setting row">
          <div className="space">
            <b>关闭窗口时最小化到托盘</b>
            <p>开启后点击窗口关闭按钮将隐藏到后台托盘，以实现 Win + E 秒级唤醒（需先启用系统托盘）。</p>
          </div>
          <button
            role="switch"
            aria-checked={status.close_to_tray}
            disabled={busy || !status.tray_enabled}
            onClick={() => toggle('close_to_tray', !status.close_to_tray)}
            className={'toggle ' + (status.close_to_tray ? 'yes' : '')}
          >
            <i />
          </button>
        </div>

        <div className="setting row">
          <div className="space">
            <div className="row" style={{ gap: 8 }}>
              <b>开机自动启动（后台静默启动）</b>
              <span className={'statusPill ' + (statePills[status.autostart.state]?.cls || 'pill-off')}>
                {statePills[status.autostart.state]?.text || '未启用'}
              </span>
            </div>
            <p>写入 HKCU\...\Run，登录后以 --background 静默运行，不弹出主窗口。</p>
          </div>
          <button
            role="switch"
            aria-checked={status.autostart.enabled}
            disabled={busy}
            onClick={() => toggle('autostart', !status.autostart.enabled)}
            className={'toggle ' + (status.autostart.enabled ? 'yes' : '')}
          >
            <i />
          </button>
        </div>
      </div>

      <div className="block">
        <h3>原始配置备份与独立恢复系统</h3>
        <div className="setting row">
          <div className="space">
            <div className="row" style={{ gap: 8 }}>
              <b>备份账本状态</b>
              <span className={'statusPill ' + (status.backup.ledger_exists ? 'pill-ok' : 'pill-off')}>
                {status.backup.ledger_exists ? `已记录 ${status.backup.tracked_entries} 项` : '尚未产生修改'}
              </span>
              <span className="tag">
                {status.backup.distribution_mode === 'installed' ? '安装版' : '便携版'}
              </span>
            </div>
            <p className="select">{status.backup.ledger_path}</p>
            <p>最近更新：{fmtUnix(status.backup.last_updated_unix)}</p>
          </div>
          <button
            className="outline"
            onClick={() => api('integration_open_recovery_dir').catch((e) => notify(String(e)))}
          >
            <FolderOpen />
            打开目录
          </button>
        </div>

        <div className="setting row">
          <div className="space">
            <div className="row" style={{ gap: 8 }}>
              <b>独立恢复程序（qixu-recovery.exe）</b>
              <span className={'statusPill ' + (status.binaries.recovery_available ? 'pill-ok' : 'pill-warn')}>
                {status.binaries.recovery_available ? '就绪（不依赖主界面）' : '未放置同目录'}
              </span>
            </div>
            <p className="select">{status.binaries.recovery_exe}</p>
            <p>使用 --dry-run 预览恢复计划，--restore 执行恢复。手动导入 .reg 前请核对内容，脚本无法检测其他程序的后续修改。</p>
          </div>
        </div>

        <div className="setting row" style={{ borderBottom: 0 }}>
          <div className="space">
            <b>一键还原 Windows 默认行为</b>
            <p>按所有权校验幂等清理栖序写入的所有 HKCU 项；若用户后续自行修改过配置将自动跳过保护。</p>
          </div>
          <button className="outline" onClick={exportReg} disabled={busy}>
            <FileDown />
            导出 .reg
          </button>
          <button
            className="dangerBtn"
            onClick={() => setConfirmRestore(true)}
            disabled={busy}
          >
            <RotateCcw />
            一键恢复资源管理器
          </button>
        </div>
      </div>

      {confirmRestore && (
        <Dialog title="确认恢复 Windows 资源管理器？" close={() => setConfirmRestore(false)}>
          <div className="callout row">
            <ShieldCheck />
            <div>
              <b>安全幂等恢复</b>
              <p>将依据备份账本还原或移除所有由栖序创建的 HKCU 注册表项，并自动跳过外部修改过的配置。</p>
            </div>
          </div>
          <div className="row end">
            <button className="outline" onClick={() => setConfirmRestore(false)}>
              取消
            </button>
            <button className="primary" onClick={restoreAll} disabled={busy}>
              <ShieldAlert />
              立即恢复默认设置
            </button>
          </div>
        </Dialog>
      )}
    </>
  )
}
