import { createRoot } from 'react-dom/client'
import { useEffect, useRef, useState } from 'react'
import { getCurrentWindow } from '@tauri-apps/api/window'
import {
  FolderOpen,
  LayoutDashboard,
  ScanSearch,
  Sparkles,
  Settings2,
  ChevronLeft,
  ChevronRight,
  ArrowUp,
  Search,
  X,
  Minus,
  Square,
  Folder,
  HardDrive,
  Star,
  LoaderCircle,
  Database,
  Check,
  ChevronDown,
  PanelLeft,
} from 'lucide-react'
import {
  api,
  active,
  usePref,
  leaf,
  parent,
  clean,
  Menu,
  Dialog,
  format,
  type System,
  type Progress,
  type Options,
} from './core'
import { FileTypeIcon, QuickAccessIcon, StatusIcon } from './icons'
import Assets, { type Page } from './assets'
import Browser from './browser'
import './style.css'

const nav: [Page, string, typeof Folder][] = [
  ['home', '概览', LayoutDashboard],
  ['files', '文件浏览', FolderOpen],
  ['scan', '资产扫描', ScanSearch],
  ['advice', '智能整理', Sparkles],
]
const win = getCurrentWindow()
function App() {
  const [system, store] = useState<System>({ quick: [], drives: [], ffmpeg: false })
  const [page, goto] = useState<Page>('files'),
    [trail, setTrail] = useState<string[]>([]),
    [cursor, move] = useState(0)
  const [term, search] = useState(''),
    [indexed, index] = useState(false),
    [editing, edit] = useState(false),
    [filter, setFilter] = useState('')
  const [status, progress] = useState<Progress>(),
    [version, update] = useState(0)
  const [message, say] = useState(''),
    [fatal, die] = useState('')
  const [pins, setPins] = usePref<string[]>('pins', []),
    [theme, setTheme] = usePref('theme', 'auto')
  const [hidden, setHidden] = usePref('hidden', false),
    [hover, setHover] = usePref('hover', true)
  const [options, setOptions] = usePref<Options>('options', {
    duplicates: true,
    images: false,
    skip: 'node_modules, .git, __pycache__',
  })
  const [collapsed, collapse] = usePref('collapsed', false),
    [target, ask] = useState('')
  const input = useRef<HTMLInputElement>(null),
    timer = useRef(0)
  const path = trail[cursor] || ''
  const name = (p: string) =>
    system.quick.find((x) => x.path === p)?.name ||
    (p.length === 3 ? '本地磁盘 (' + p.slice(0, 2) + ')' : leaf(p))
  const notify = (s: string) => {
    say(s)
    clearTimeout(timer.current)
    timer.current = window.setTimeout(() => say(''), 3300)
  }
  function reset() {
    edit(false)
    search('')
    index(false)
    setFilter('')
  }
  function go(raw: string) {
    let p = clean(raw)
    if (!p) return
    goto('files')
    reset()
    if (path !== p) {
      setTrail([...trail.slice(0, cursor + 1), p])
      move(trail.length ? cursor + 1 : 0)
    }
  }
  function pin(p: string) {
    const has = pins.includes(p)
    setPins(has ? pins.filter((v) => v !== p) : [...pins, p])
    notify(has ? '已取消收藏' : '已添加到收藏')
  }
  function jump(i: number) {
    if (i < 0 || i >= trail.length) return
    reset()
    goto('files')
    move(i)
  }
  async function pick() {
    try {
      const p = await api<string | null>('pick')
      if (p) go(p)
    } catch (e) {
      notify(String(e))
    }
  }
  async function scan(p?: string) {
    if (active(status)) {
      goto('scan')
      notify('已有扫描任务正在运行')
      return
    }
    try {
      const root = p || (await api<string>('pick'))
      if (root) ask(root)
    } catch (e) {
      notify(String(e))
    }
  }
  async function start() {
    try {
      await api('scan_folder', { path: target, options })
      ask('')
      goto('scan')
      progress(await api<Progress>('progress'))
      update((n) => n + 1)
    } catch (e) {
      notify(String(e))
    }
  }
  useEffect(() => {
    api<System>('places')
      .then((s) => {
        store(s)
        const initial = (s.quick.find((d) => d.name === '图片') || s.quick[0] || s.drives[0])?.path
        if (initial) setTrail([initial])
        else goto('home')
      })
      .catch((e) => die(String(e)))
    api<Progress>('progress').then(progress)
  }, [])
  const busy = active(status)
  useEffect(() => {
    if (!busy) return
    let stopped = false,
      id = 0
    async function tick() {
      try {
        const s = await api<Progress>('progress')
        if (stopped) return
        progress(s)
        if (!active(s)) {
          update((n) => n + 1)
          notify(
            s.phase === 'done'
              ? '扫描完成 · ' + s.files.toLocaleString() + ' 个文件'
              : s.message || '已停止扫描',
          )
          return
        }
      } catch (e) {
        notify(String(e))
      }
      if (!stopped) id = window.setTimeout(tick, 550)
    }
    tick()
    return () => {
      stopped = true
      clearTimeout(id)
    }
  }, [busy])
  useEffect(() => {
    document.documentElement.dataset.theme = theme
  }, [theme])
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (document.querySelector('.viewer,.shade')) return
      if (e.ctrlKey && ['l', 'k', 'f', 'o'].includes(e.key.toLowerCase())) {
        e.preventDefault()
        if (e.key === 'o') {
          pick()
          return
        }
        goto('files')
        if (e.key === 'l') {
          edit(true)
          return
        }
        if (e.key === 'k') index(true)
        requestAnimationFrame(() => {
          input.current?.focus()
          input.current?.select()
        })
        return
      }
      if (e.target instanceof HTMLInputElement || page !== 'files') return
      if (e.altKey && e.key === 'ArrowLeft') {
        e.preventDefault()
        jump(cursor - 1)
      }
      if (e.altKey && e.key === 'ArrowRight') {
        e.preventDefault()
        jump(cursor + 1)
      }
      if (e.key === 'Backspace' || (e.altKey && e.key === 'ArrowUp')) go(parent(path))
    }
    window.addEventListener('keydown', key)
    return () => window.removeEventListener('keydown', key)
  })
  const parts = path.split('\\').filter(Boolean)
  const link = (p: string, icon: React.ReactNode, title: string, extra?: React.ReactNode) => (
    <button
      key={p}
      title={p}
      className={page === 'files' && !indexed && path === p ? 'here' : ''}
      onClick={() => go(p)}
    >
      {icon}
      <span className="ellipsis">{title}</span>
      {extra}
    </button>
  )
  return (
    <div
      className={'app ' + (collapsed ? 'mini' : '')}
      onContextMenu={(e) => {
        if (!(e.target as HTMLElement).closest('input,.select')) e.preventDefault()
      }}
    >
      <aside className="sidebar">
        <div className="brand" data-tauri-drag-region>
          <img src="/qixu.svg" alt="" />
          <b>栖序</b>
          <span>Qixu</span>
        </div>
        <nav>
          {nav.map(([key, title, Glyph]) => (
            <button
              key={key}
              title={title}
              className={page === key ? 'active' : ''}
              onClick={() => goto(key)}
            >
              <Glyph />
              <span>{title}</span>
              {key === 'scan' && busy && <StatusIcon kind="loading" size={16} />}
            </button>
          ))}
        </nav>
        <div className="sideScroll">
          {!!pins.length && (
            <>
              <h4>收藏</h4>
              {pins.map((x) =>
                link(
                  x,
                  <Star className="pinIcon" fill="currentColor" />,
                  name(x),
                  <span
                    className="unpin"
                    title="取消收藏"
                    onClick={(e) => {
                      e.stopPropagation()
                      pin(x)
                    }}
                  >
                    <X size={13} />
                  </span>,
                ),
              )}
            </>
          )}
          <h4>快速访问</h4>
          {system.quick.map((x) => link(x.path, <QuickAccessIcon name={x.name} />, x.name))}
          <h4>此电脑</h4>
          {system.drives.map((d) => {
            const pct = (1 - d.free / d.total) * 100
            const level = pct > 92 ? 'danger' : pct > 80 ? 'warn' : ''
            return link(
              d.path,
              <HardDrive className="driveIcon" />,
              name(d.path),
              <span className="meter" title={'可用 ' + format(d.free)}>
                <i className={level} style={{ width: pct + '%' }} />
              </span>,
            )
          })}
        </div>
        <div className="bottom">
          {busy && (
            <button title="查看扫描进度" onClick={() => goto('scan')}>
              <StatusIcon kind="loading" size={16} />
              <span>已发现 {status?.files.toLocaleString()} 个文件</span>
            </button>
          )}
          <button
            title="设置"
            className={page === 'settings' ? 'active' : ''}
            onClick={() => goto('settings')}
          >
            <Settings2 />
            <span>设置</span>
          </button>
        </div>
      </aside>
      <main>
        <header
          className="row"
          data-tauri-drag-region
          onDoubleClick={(e) => {
            if (e.target === e.currentTarget) win.toggleMaximize()
          }}
        >
          <button className="icon" title="切换侧栏" onClick={() => collapse(!collapsed)}>
            <PanelLeft />
          </button>
          {page === 'files' ? (
            <>
              <div className="row history">
                <button
                  className="icon"
                  title="后退 Alt+←"
                  disabled={!cursor}
                  onClick={() => jump(cursor - 1)}
                >
                  <ChevronLeft />
                </button>
                <button
                  className="icon"
                  title="前进 Alt+→"
                  disabled={cursor >= trail.length - 1}
                  onClick={() => jump(cursor + 1)}
                >
                  <ChevronRight />
                </button>
                <button
                  className="icon"
                  title="向上一级"
                  disabled={path.length <= 3}
                  onClick={() => go(parent(path))}
                >
                  <ArrowUp />
                </button>
              </div>
              {editing ? (
                <input
                  className="address"
                  defaultValue={path}
                  autoFocus
                  onFocus={(e) => e.target.select()}
                  onBlur={() => edit(false)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') go(e.currentTarget.value)
                    if (e.key === 'Escape') edit(false)
                  }}
                />
              ) : (
                <div className="crumbs" title={path + '  ·  Ctrl+L 编辑路径'} onClick={() => edit(true)}>
                  {indexed ? (
                    <>
                      <Database size={15} /> 所有已索引目录
                    </>
                  ) : (
                    parts.map((x, i) => {
                      const partial = clean(parts.slice(0, i + 1).join('\\'))
                      if (i > 0 && i < parts.length - 3) return i === 1 ? <span key={i}>…</span> : null
                      return (
                        <div className="row" key={i}>
                          {i > 0 && <ChevronRight size={13} />}
                          <button
                            className="ellipsis"
                            onClick={(e) => {
                              e.stopPropagation()
                              if (i === parts.length - 1) edit(true)
                              else go(partial)
                            }}
                          >
                            {i === 0 ? x : name(partial)}
                          </button>
                        </div>
                      )
                    })
                  )}
                </div>
              )}
            </>
          ) : (
            <span className="space" data-tauri-drag-region />
          )}
          <div className="search row">
            <Menu
              label={
                <>
                  <Search />
                  <ChevronDown size={11} />
                </>
              }
              title="搜索范围"
              iconOnly
            >
              <button
                onClick={() => {
                  goto('files')
                  index(false)
                  input.current?.focus()
                }}
              >
                当前文件夹 {!indexed && <Check />}
              </button>
              <button
                onClick={() => {
                  goto('files')
                  index(true)
                  input.current?.focus()
                }}
              >
                全部索引 {indexed && <Check />}
              </button>
            </Menu>
            <input
              ref={input}
              value={term}
              onFocus={() => goto('files')}
              placeholder={indexed ? '搜索全部索引' : '搜索当前文件夹'}
              onChange={(e) => search(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Escape') {
                  reset()
                  e.currentTarget.blur()
                }
              }}
            />
            {term || indexed ? (
              <button className="icon" onClick={reset}>
                <X />
              </button>
            ) : (
              <kbd>Ctrl F</kbd>
            )}
          </div>
          <div className="window row">
            <button onClick={() => win.minimize()} title="最小化">
              <Minus />
            </button>
            <button onClick={() => win.toggleMaximize()} title="最大化 / 还原">
              <Square />
            </button>
            <button title="关闭" onClick={() => win.close()}>
              <X />
            </button>
          </div>
        </header>
        {fatal ? (
          <div className="empty">{fatal}</div>
        ) : page === 'files' ? (
          path ? (
            <Browser
              path={path}
              name={name(path)}
              term={term}
              indexed={indexed}
              go={go}
              pick={pick}
              notify={notify}
              hidden={hidden}
              hover={hover}
              pin={pin}
              pinned={pins.includes(path)}
              scan={scan}
              reset={reset}
              filter={filter}
              setFilter={setFilter}
              version={version}
            />
          ) : (
            <div className="empty">
              <LoaderCircle className="spin" />
            </div>
          )
        ) : (
          <Assets
            key={page}
            page={page}
            goto={goto}
            system={system}
            status={status}
            version={version}
            go={go}
            notify={notify}
            scan={scan}
            options={options}
            setOptions={setOptions}
            theme={theme}
            setTheme={setTheme}
            hidden={hidden}
            setHidden={setHidden}
            hover={hover}
            setHover={setHover}
          />
        )}
      </main>
      {target && (
        <Dialog title="扫描文件夹" close={() => ask('')}>
          <div className="target row">
            <FileTypeIcon file={{ kind: 'folder', ext: '' }} size={22} />
            <div className="select">{target}</div>
          </div>
          <p>索引此目录和子目录，文件内容仅在本机处理。可随时停止，重新扫描会复用未变更的记录。</p>
          <label>
            <input
              type="checkbox"
              checked={options.duplicates}
              onChange={(e) => setOptions({ ...options, duplicates: e.target.checked })}
            />
            比对内容完全重复的文件
          </label>
          <label>
            <input
              type="checkbox"
              checked={options.images}
              onChange={(e) => setOptions({ ...options, images: e.target.checked })}
            />
            分析相似图片（耗时较长）
          </label>
          {options.skip && <p>忽略目录　{options.skip}</p>}
          <div className="row end">
            <button className="outline" onClick={() => ask('')}>
              取消
            </button>
            <button className="primary" onClick={start}>
              <ScanSearch />
              开始扫描
            </button>
          </div>
        </Dialog>
      )}
      {message && <div className="toast">{message}</div>}
    </div>
  )
}
createRoot(document.getElementById('root')!).render(<App />)
