import { useEffect, useState } from 'react'
import {
  ArrowRight,
  FolderOpen,
  ScanSearch,
  ChevronRight,
  ChevronLeft,
  LoaderCircle,
  Square,
  FileStack,
  Folder,
  Copy,
  Clock3,
  Images,
  Files,
  Database,
  HardDrive,
  FolderSearch,
  FolderGit2,
  Trash2,
  RefreshCw,
  FileQuestion,
  FileClock,
  ChartPie,
} from 'lucide-react'
import { FileTypeIcon, StatusIcon, panelTones } from './icons'
import {
  active,
  api,
  count,
  format,
  Icon,
  kinds,
  leaf,
  date,
  launch,
  Dialog,
  type Notify,
  type Progress,
  type Item,
  type Options,
  type Summary,
  type System,
  type Drive,
} from './core'
import { Viewer } from './preview'
import IntegrationSettings from './integration'
import ProjectArchaeology from './archaeology'
import SoftwareArchaeology from './software'
import SpaceValueView from './space'
import AssetTopology from './topology'
import GovernanceCenter from './governance'
export type Page = 'home' | 'files' | 'scan' | 'advice' | 'settings'
type Props = {
  page: Page
  goto: (page: Page) => void
  system: System
  status?: Progress
  version: number
  bumpVersion?: () => void
  scanSection?: string
  setScanSection?: (v: string) => void
  go: (path: string) => void
  notify: Notify
  scan: (path?: string) => void
  options: Options
  setOptions: (v: Options) => void
  theme: string
  setTheme: (v: string) => void
  hover: boolean
  setHover: (v: boolean) => void
  hidden: boolean
  setHidden: (v: boolean) => void
  settingsTab?: 'general' | 'integration'
  setSettingsTab?: (v: 'general' | 'integration') => void
  integrationTick?: number
}
const panels: Record<string, [string, typeof Folder, string]> = {
  large: ['大文件', Files, '按文件逻辑大小排序'],
  folders: ['大文件夹', Folder, '包含所有已扫描的子目录，父子目录大小不能相加'],
  dups: ['重复内容', Copy, '同组标识代表大小与 BLAKE3 摘要一致，操作前请核实原件和备份'],
  similar: ['相似图片', Images, '按画面相似度匹配，每张图片最多推荐一张先前发现的近似图片'],
  old: ['长期未修改', Clock3, '上次修改在一年以前，未记录访问时间'],
  empty: ['空文件夹', FolderSearch, '目录中未发现任何条目'],
  projects: ['项目目录', FolderGit2, '根据清单文件推测项目类型，时间取目录及子项最新修改时间'],
  temporary: ['可能的临时文件', FileClock, '依据扩展名筛选，请检查文件是否仍在使用'],
  copies: ['可能的副本', FileQuestion, '名称含副本标记或编号，内容未必相同'],
}
const phases: Record<string, string> = {
  walk: '正在索引',
  hash: '比对文件内容',
  images: '分析相似图片',
  done: '扫描完成',
  error: '扫描失败',
  cancelled: '扫描已停止',
}
export function Status({ s }: { s: Progress }) {
  const busy = active(s)
  const state = busy ? 'running' : s.phase === 'done' ? 'done' : s.phase === 'error' ? 'failed' : 'warn'
  const iconKind = busy ? 'loading' : s.phase === 'done' ? 'success' : s.phase === 'error' ? 'error' : 'warning'
  return (
    <div className={'status ' + state}>
      <div className="row">
        <StatusIcon kind={iconKind} size={18} />
        <b>{phases[s.phase]}</b>
        <span className="ellipsis" title={s.root}>
          {s.root}
        </span>
        <span className="space" />
        {busy && (
          <button className="outline" onClick={() => api('cancel')}>
            <Square />
            停止
          </button>
        )}
      </div>
      <div className="row progressInfo">
        <span>{count(s.files)} 个文件</span>
        <span>{count(s.folders)} 个文件夹</span>
        <span>{format(s.bytes)}</span>
        <span>新增或变化 {count(s.updated)} 项</span>
        {!!s.skipped && <span>跳过 {s.skipped} 项</span>}
        {!!s.errors && <span>读取失败 {s.errors} 项</span>}
      </div>
      {busy && (
        <>
          <div className="progress">
            <i
              className={s.phase === 'walk' ? 'indeterminate' : ''}
              style={{ width: s.phase === 'walk' ? '30%' : (100 * s.processed) / (s.total || 1) + '%' }}
            />
          </div>
          <div className="row">
            <small className="ellipsis">{s.current}</small>
            {s.phase !== 'walk' && (
              <small>
                {count(s.processed)} / {count(s.total)}
              </small>
            )}
          </div>
        </>
      )}
      {s.message && <p>{s.message}</p>}
    </div>
  )
}
function Disk({ drive: d, go }: { drive: Drive; go: (p: string) => void }) {
  const pct = 100 * (1 - d.free / d.total)
  const level = pct > 92 ? 'danger' : pct > 80 ? 'warn' : ''
  return (
    <button className="disk" onClick={() => go(d.path)}>
      <div className="row">
        <span className="diskIcon">
          <HardDrive />
        </span>
        <b>本地磁盘 ({d.path.slice(0, 2)})</b>
        <span className="space" />
        <ChevronRight />
      </div>
      <div className="progress">
        <i className={level} style={{ width: pct + '%' }} />
      </div>
      <small>
        可用 {format(d.free)}，共 {format(d.total)}
      </small>
    </button>
  )
}
function Toggle({
  title,
  hint,
  value,
  set,
}: {
  title: string
  hint: string
  value: boolean
  set: (v: boolean) => void
}) {
  return (
    <div className="setting row">
      <div>
        <b>{title}</b>
        <p>{hint}</p>
      </div>
      <span className="space" />
      <button
        role="switch"
        aria-checked={value}
        onClick={() => set(!value)}
        className={'toggle ' + (value ? 'yes' : '')}
      >
        <i />
      </button>
    </div>
  )
}
function ReportList({
  section,
  root,
  version,
  go,
  notify,
}: {
  section: string
  root: string
  version: number
  go: (p: string) => void
  notify: Notify
}) {
  const [page, set] = useState(0),
    [result, put] = useState<{ items: Item[]; more: boolean }>(),
    [idx, select] = useState(-1),
    [other, compare] = useState(false),
    [error, fail] = useState('')
  useEffect(() => {
    let valid = true
    put(undefined)
    select(-1)
    fail('')
    api<{ items: Item[]; more: boolean }>('report', { root, section, offset: page * 60 })
      .then((v) => {
        if (valid) put(v)
      })
      .catch((e) => {
        if (valid) fail(String(e))
      })
    return () => {
      valid = false
    }
  }, [root, section, page, version])
  const items = result?.items || []
  const pair = section === 'similar'
  const current = items[idx]
  const chosen =
    pair && other && current
      ? {
          ...current,
          path: current.note!,
          name: leaf(current.note!),
          ext: current.note!.split('.').pop()!.toLowerCase(),
          bytes: -1,
        }
      : current
  const open = (f: Item, i: number, b = false) => {
    if (f.kind === 'folder') go(f.path)
    else {
      compare(b)
      select(i)
    }
  }
  return (
    <div className="results">
      <div className="row">
        <small>{panels[section]?.[2] || '按占用空间从大到小显示'}</small>
        <span className="space" />
        {(page > 0 || result?.more) && (
          <>
            <button className="icon" disabled={!page} onClick={() => set(page - 1)}>
              <ChevronLeft />
            </button>
            {page + 1}
            <button className="icon" disabled={!result?.more} onClick={() => set(page + 1)}>
              <ChevronRight />
            </button>
          </>
        )}
      </div>
      <div className="resultScroll" key={page}>
        {error ? (
          <div className="errorBanner row">
            <StatusIcon kind="error" size={16} />
            <span>{error}</span>
          </div>
        ) : !result ? (
          <div className="resultLoading row">
            <StatusIcon kind="loading" size={22} />
            <span>正在加载…</span>
          </div>
        ) : !items.length ? (
          <p>当前范围没有对应记录。</p>
        ) : (
          items.map((f, i) => (
            <div className="result row" key={f.path}>
              <Icon file={f} size={26} />
              <div className="space">
                <button className="plain ellipsis" onClick={() => open(f, i)} title={f.path}>
                  {f.name}
                </button>
                <small className="ellipsis select" title={f.path}>
                  {f.path}
                </small>
                {pair && (
                  <button className="plain link ellipsis" onClick={() => open(f, i, true)} title={f.note}>
                    对比 · {f.note}
                  </button>
                )}
              </div>
              {f.note && !pair && (
                <span className="tag">{section === 'dups' ? '组 ' + f.note : f.note}</span>
              )}
              <small>{date(f.mtime, true)}</small>
              <b>{format(f.bytes)}</b>
              <button
                title="在资源管理器中定位"
                className="icon"
                onClick={() => launch(f.path, true, notify)}
              >
                <FolderOpen />
              </button>
            </div>
          ))
        )}
      </div>
      {chosen && (
        <Viewer
          key={chosen.path}
          file={chosen}
          close={() => select(-1)}
          notify={notify}
          prev={
            pair ? (other ? () => compare(false) : undefined) : idx > 0 ? () => select(idx - 1) : undefined
          }
          next={
            pair
              ? !other
                ? () => compare(true)
                : undefined
              : idx < items.length - 1
                ? () => select(idx + 1)
                : undefined
          }
        />
      )}
    </div>
  )
}
export default function Assets(p: Props) {
  const { page, system, status, options, notify, go } = p
  const [root, scope] = useState(''),
    [s, put] = useState<Summary>(),
    [error, fail] = useState(''),
    [version, update] = useState(0),
    [localSection, setLocalSection] = useState('large'),
    [dialog, setDialog] = useState('')
  const section = p.scanSection ?? localSection
  const choose = p.setScanSection ?? setLocalSection
  const bump = p.bumpVersion ?? (() => update((v) => v + 1))
  const [store, save] = useState<{ size: number; count: number; db: string; dbSize: number }>(),
    [remove, ask] = useState(''),
    [localTab, setLocalTab] = useState<'general' | 'integration'>('general')
  const settingsTab = p.settingsTab ?? localTab
  const setSettingsTab = p.setSettingsTab ?? setLocalTab
  const busy = active(status)
  function storage(clear = false) {
    api<typeof store>('storage', { clear })
      .then(save)
      .catch((e) => notify(String(e)))
  }
  useEffect(() => {
    if (page === 'settings') storage()
  }, [page, p.version])
  useEffect(() => {
    let valid = true
    fail('')
    api<Summary>('report', { root, section: 'summary', offset: 0 })
      .then((r) => {
        if (valid) put(r)
      })
      .catch((e) => {
        if (valid) fail(String(e))
      })
    return () => {
      valid = false
    }
  }, [p.version, root, version])
  const roots = s?.roots || []
  const groups = s?.groups.filter((v) => v.kind !== 'folder') || []
  const folders = s?.groups.find((v) => v.kind === 'folder')?.count || 0
  const files = groups.reduce((a, b) => a + b.count, 0),
    bytes = groups.reduce((a, b) => a + b.bytes, 0)
  const titles = { home: '概览', files: '文件浏览', scan: '资产扫描', advice: '智能治理', settings: '设置' }
  let angle = 0
  const stops = groups
    .filter((g) => g.bytes > 0)
    .map((g) => {
      const start = angle
      angle += (g.bytes / bytes) * 360
      return kinds[g.kind][2] + ' ' + start + 'deg ' + angle + 'deg'
    })
    .join(',')
  const entries =
    page === 'settings' || page === 'scan' ? (
      <div className="block">
        <h3>
          扫描范围 <small>{roots.length} 个目录</small>
        </h3>
        {roots.map((r) => (
          <div className="setting row" key={r.path}>
            <FileTypeIcon file={{ kind: 'folder', ext: '' }} size={22} />
            <div className="space">
              <button className="plain ellipsis" title={r.path} onClick={() => go(r.path)}>
                {r.path}
              </button>
              <p>
                {r.complete
                  ? '上次扫描 ' + date(r.last) + '　跳过 ' + r.skipped + ' 项 · 失败 ' + r.errors + ' 项'
                  : busy
                    ? '扫描进行中'
                    : '上次扫描未完成，结果可能不完整'}
              </p>
            </div>
            <button className="flat" disabled={busy} onClick={() => p.scan(r.path)}>
              <RefreshCw />
              增量扫描
            </button>
            {page === 'settings' && (
              <button className="icon" title="移除索引" disabled={busy} onClick={() => ask(r.path)}>
                <Trash2 />
              </button>
            )}
          </div>
        ))}
        {!roots.length && <p>尚未添加扫描目录。</p>}
      </div>
    ) : null
  return (
    <div className="pageScroll">
      <div className="page">
        <div className="row pageTitle">
          <h1>{titles[page]}</h1>
          <span className="space" />
          {!!roots.length && page !== 'settings' && (
            <select aria-label="筛选扫描范围" value={root} onChange={(e) => scope(e.target.value)}>
              <option value="">全部索引范围</option>
              {roots.map((r) => (
                <option key={r.path}>{r.path}</option>
              ))}
            </select>
          )}
          {page !== 'advice' && (
            <button className="primary" onClick={() => p.scan()} disabled={busy}>
              <ScanSearch />
              选择目录扫描
            </button>
          )}
        </div>
        {error && <p>{error}</p>}
        {page === 'settings' ? (
          <>
            <div className="tools row" style={{ margin: '0 0 22px', minHeight: 44 }}>
              <div className="tabs">
                <button
                  className={settingsTab === 'general' ? 'chosen' : ''}
                  onClick={() => setSettingsTab('general')}
                >
                  常规设置
                </button>
                <button
                  className={settingsTab === 'integration' ? 'chosen' : ''}
                  onClick={() => setSettingsTab('integration')}
                >
                  系统集成
                </button>
              </div>
            </div>
            {settingsTab === 'integration' ? (
              <IntegrationSettings notify={notify} refreshSignal={p.integrationTick || 0} />
            ) : (
              <>
            <div className="block">
              <h3>外观与浏览</h3>
              <div className="setting row">
                <b>主题</b>
                <span className="space" />
                <div className="switch">
                  {['跟随系统', '浅色', '深色'].map((s, i) => (
                    <button
                      key={s}
                      className={p.theme === ['auto', 'light', 'dark'][i] ? 'on' : ''}
                      onClick={() => p.setTheme(['auto', 'light', 'dark'][i])}
                    >
                      {s}
                    </button>
                  ))}
                </div>
              </div>
              <Toggle
                title="悬停预览"
                hint="关闭预览侧栏时，鼠标悬停可放大图片或视频封面"
                value={p.hover}
                set={p.setHover}
              />
              <Toggle
                title="显示隐藏项"
                hint="浏览时包含隐藏文件、系统文件和点号开头的项目"
                value={p.hidden}
                set={p.setHidden}
              />
            </div>
            <div className="block">
              <h3>扫描偏好</h3>
              <Toggle
                title="比对重复文件"
                hint="仅为同大小的非空文件计算 BLAKE3 摘要，复用已有结果"
                value={options.duplicates}
                set={(v) => p.setOptions({ ...options, duplicates: v })}
              />
              <Toggle
                title="查找相似图片"
                hint="按目录范围分析常用位图格式，会增加扫描时间和内存占用"
                value={options.images}
                set={(v) => p.setOptions({ ...options, images: v })}
              />
              <div className="setting">
                <b>忽略的文件夹名称</b>
                <p>使用逗号分隔，下一次扫描生效。自动跳过回收站、重解析点和离线文件。</p>
                <input
                  value={options.skip}
                  onChange={(e) => p.setOptions({ ...options, skip: e.target.value })}
                />
              </div>
            </div>
            {entries}
            <div className="block">
              <h3>本机数据</h3>
              <div className="setting row">
                <div>
                  <b>缩略图缓存 · {format(store?.size)}</b>
                  <p>{count(store?.count)} 个缓存文件，启动时自动清理超过 768 MB 的旧缩略图</p>
                </div>
                <span className="space" />
                <button className="outline" disabled={!store?.count} onClick={() => storage(true)}>
                  清空缓存
                </button>
              </div>
              <div className="setting">
                <b>SQLite 索引 · {format(store?.dbSize)}</b>
                <p className="select">{store?.db}</p>
              </div>
              <div className="setting">
                <b>视频缩略图</b>
                <p className="row inlineStatus">
                  <StatusIcon kind={system.ffmpeg ? 'success' : 'warning'} size={15} />
                  <span>
                    {system.ffmpeg
                      ? '已检测到 FFmpeg，可提取视频画面'
                      : '未找到 FFmpeg，可将 ffmpeg.exe 放到程序旁或加入 PATH 后重启'}
                  </span>
                </p>
              </div>
            </div>
            <p>栖序 Qixu · 0.1.0　所有分析均在本机运行</p>
              </>
            )}
            {remove && (
              <Dialog title="移除此目录的索引？" close={() => ask('')}>
                <p className="select">{remove}</p>
                <p>该目录的扫描记录和分析结果会从本机数据库移除。原始文件保持不变。</p>
                <div className="row end">
                  <button className="outline" onClick={() => ask('')}>
                    取消
                  </button>
                  <button
                    className="primary"
                    onClick={() =>
                      api('forget', { root: remove })
                        .then(() => {
                          ask('')
                          scope('')
                          update(version + 1)
                          storage()
                        })
                        .catch((e) => notify(String(e)))
                    }
                  >
                    移除索引
                  </button>
                </div>
              </Dialog>
            )}
          </>
        ) : (
          <>
            {page === 'home' && (
              <div className="block">
                <h3>磁盘空间</h3>
                <div className="disks">
                  {system.drives.map((d) => (
                    <Disk drive={d} go={go} key={d.path} />
                  ))}
                </div>
              </div>
            )}
            {page === 'scan' && status?.phase && <Status s={status} />}
            {!s && !error ? (
              <LoaderCircle className="spin" />
            ) : !roots.length ? (
              <div className="welcome">
                <div className="badge">
                  <ScanSearch />
                </div>
                <h2>{busy ? '正在建立本地索引' : '从一个常用文件夹开始'}</h2>
                <p>
                  选择下载、图片或项目目录，查看空间分布、重复文件和整理建议。
                  <br />
                  扫描在后台进行，原始文件保持不变。
                </p>
                {!busy && (
                  <button className="primary" onClick={() => p.scan()}>
                    <FolderOpen />
                    选择文件夹
                  </button>
                )}
              </div>
            ) : (
              s && (
                <>
                  {roots.some((r) => (!root || root === r.path) && !r.complete) && (
                    <div className="warning row">
                      <StatusIcon kind="warning" size={16} />
                      <span>有目录尚未完成扫描，以下统计可能不完整。</span>
                    </div>
                  )}
                  {page === 'advice' ? (
                    <GovernanceCenter
                      root={root}
                      version={p.version}
                      go={go}
                      notify={notify}
                      bumpVersion={bump}
                    />
                  ) : (
                    <>
                      <div className="metrics">
                        {(
                          [
                            [Database, '已索引空间', format(bytes)],
                            [FileStack, '文件', count(files)],
                            [Folder, '文件夹', count(folders)],
                            [Copy, '重复内容', format(s.saved)],
                          ] as const
                        ).map(([Glyph, title, num]) => (
                          <div key={title}>
                            <span className="row">
                              <Glyph />
                              {title}
                            </span>
                            <strong>{num}</strong>
                          </div>
                        ))}
                      </div>
                      <div className="analysis">
                        <div className="block">
                          <h3>空间分布</h3>
                          <div className="distribution">
                            <div
                              className="ring"
                              style={{
                                background: stops ? 'conic-gradient(' + stops + ')' : 'var(--line)',
                              }}
                            >
                              <div>
                                <ChartPie />
                                <b>{format(bytes)}</b>
                              </div>
                            </div>
                            <div className="legend">
                              {groups.map((g) => (
                                <button key={g.kind} onClick={() => setDialog(g.kind)}>
                                  <i style={{ background: kinds[g.kind][2] }} />
                                  {kinds[g.kind][0]}
                                  <small>{count(g.count)}</small>
                                  <span className="space" />
                                  <b>{format(g.bytes)}</b>
                                </button>
                              ))}
                            </div>
                          </div>
                        </div>
                        <div className="block">
                          <h3>扫描发现</h3>
                          {(['dups', 'similar', 'empty', 'old', 'projects'] as const).map((k) => {
                            const [label, Glyph] = panels[k]
                            const tone = panelTones[k] || 'slate'
                            return (
                              <button
                                key={k}
                                className="finding"
                                onClick={() => {
                                  if (k === 'projects') {
                                    p.goto('scan')
                                    choose('projects')
                                  } else {
                                    setDialog(k)
                                  }
                                }}
                              >
                                <span className={'toneBadge tone-' + tone}>
                                  <Glyph />
                                </span>
                                {label}
                                <span className="space" />
                                <b>
                                  {count(s[k])}
                                  {k === 'dups' ? ' 组' : k === 'similar' ? ' 对' : ''}
                                </b>
                                <ChevronRight />
                              </button>
                            )
                          })}
                        </div>
                      </div>
                      {page === 'home' ? (
                        <button className="flat link" onClick={() => p.goto('scan')}>
                          查看文件与文件夹排名 <ArrowRight />
                        </button>
                      ) : (
                        <>
                          <div className="block">
                            <div className="tabs">
                              {(
                                [
                                  ['large', '大文件'],
                                  ['folders', '大文件夹'],
                                  ['projects', '项目考古'],
                                  ['software', '软件考古'],
                                  ['space', '空间价值'],
                                  ['topology', '资产拓扑'],
                                ] as const
                              ).map(([k, label]) => (
                                <button
                                  className={section === k ? 'chosen' : ''}
                                  key={k}
                                  onClick={() => choose(k)}
                                >
                                  {label}
                                </button>
                              ))}
                            </div>
                            {section === 'projects' ? (
                              <ProjectArchaeology root={root} version={p.version} go={go} notify={notify} />
                            ) : section === 'software' ? (
                              <SoftwareArchaeology version={p.version} go={go} notify={notify} bumpVersion={bump} />
                            ) : section === 'space' ? (
                              <SpaceValueView root={root} version={p.version} go={go} notify={notify} />
                            ) : section === 'topology' ? (
                              <AssetTopology root={root} version={p.version} go={go} notify={notify} />
                            ) : (
                              <ReportList
                                section={section}
                                root={root}
                                key={section + root}
                                version={p.version}
                                go={go}
                                notify={notify}
                              />
                            )}
                          </div>
                          {entries}
                        </>
                      )}
                    </>
                  )}
                </>
              )
            )}
          </>
        )}
        {dialog && (
          <Dialog title={panels[dialog]?.[0] || kinds[dialog][0]} close={() => setDialog('')}>
            <ReportList section={dialog} root={root} version={p.version} notify={notify} go={go} />
          </Dialog>
        )}
      </div>
    </div>
  )
}
