import { createRoot } from 'react-dom/client'
import { useEffect, useRef, useState } from 'react'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { listen } from '@tauri-apps/api/event'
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
  Plus,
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
  type ClipboardState,
  type DragPayload,
  type OpProgress,
  type ConflictItem,
} from './core'
import { FileTypeIcon, QuickAccessIcon, StatusIcon } from './icons'
import Assets, { type Page } from './assets'
import Browser from './browser'
import './style.css'

type TabItem = {
  id: string
  trail: string[]
  cursor: number
  term: string
  indexed: boolean
  filter: string
}

const nav: [Page, string, typeof Folder][] = [
  ['home', '概览', LayoutDashboard],
  ['files', '文件浏览', FolderOpen],
  ['scan', '资产扫描', ScanSearch],
  ['advice', '智能治理', Sparkles],
]
const win = getCurrentWindow()
let tabSeq = 1
function makeTab(initialPath?: string): TabItem {
  return {
    id: 'tab-' + tabSeq++,
    trail: initialPath ? [clean(initialPath)] : [],
    cursor: 0,
    term: '',
    indexed: false,
    filter: '',
  }
}

function App() {
  const [system, store] = useState<System>({ quick: [], drives: [], ffmpeg: false })
  const [page, goto] = useState<Page>('files'),
    [scanSection, setScanSection] = useState<string>('projects'),
    [settingsTab, setSettingsTab] = useState<'general' | 'integration'>('general'),
    [integrationTick, bumpIntegration] = useState(0)
  const [tabs, setTabs] = useState<TabItem[]>(() => [makeTab()]),
    [activeTabId, setActiveTabId] = useState<string>('tab-1')
  const [editing, edit] = useState(false)
  const [status, progress] = useState<Progress>(),
    [version, update] = useState(0)
  const [opProg, setOpProg] = useState<OpProgress>()
  const [clipboard, setClipboard] = useState<ClipboardState | null>(null)
  const [drag, setDrag] = useState<DragPayload | null>(null)
  const [dropConflicts, setDropConflicts] = useState<{
    sources: string[]
    destDir: string
    kind: 'copy' | 'move'
    conflicts: ConflictItem[]
  } | null>(null)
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
    timer = useRef(0),
    defaultRootRef = useRef('')

  const activeTab = tabs.find((t) => t.id === activeTabId) || tabs[0]
  const trail = activeTab.trail,
    cursor = activeTab.cursor,
    term = activeTab.term,
    indexed = activeTab.indexed,
    filter = activeTab.filter
  const path = trail[cursor] || ''

  const name = (p: string) =>
    system.quick.find((x) => x.path === p)?.name ||
    (p.length === 3 ? '本地磁盘 (' + p.slice(0, 2) + ')' : leaf(p))

  const notify = (s: string) => {
    say(s)
    clearTimeout(timer.current)
    timer.current = window.setTimeout(() => say(''), 3300)
  }

  function updateTab(id: string, fn: (t: TabItem) => TabItem) {
    setTabs((prev) => prev.map((t) => (t.id === id ? fn(t) : t)))
  }

  function reset() {
    edit(false)
    updateTab(activeTab.id, (t) => ({ ...t, term: '', indexed: false, filter: '' }))
  }

  function go(raw: string) {
    const p = clean(raw)
    if (!p) return
    goto('files')
    edit(false)
    updateTab(activeTab.id, (t) => {
      const cur = t.trail[t.cursor] || ''
      const nextTrail = cur !== p ? [...t.trail.slice(0, t.cursor + 1), p] : t.trail
      const nextCursor = cur !== p ? (t.trail.length ? t.cursor + 1 : 0) : t.cursor
      return {
        ...t,
        trail: nextTrail,
        cursor: nextCursor,
        term: '',
        indexed: false,
        filter: '',
      }
    })
  }

  function newTab(initialPath?: string) {
    const targetPath = initialPath ? clean(initialPath) : path || defaultRootRef.current
    const t = makeTab(targetPath || undefined)
    setTabs((prev) => [...prev, t])
    setActiveTabId(t.id)
    goto('files')
    edit(false)
  }

  function closeTab(id: string) {
    if (tabs.length <= 1) return
    const idx = tabs.findIndex((t) => t.id === id)
    const next = tabs.filter((t) => t.id !== id)
    setTabs(next)
    if (activeTab.id === id) {
      const fallback = next[Math.min(idx, next.length - 1)]
      setActiveTabId(fallback.id)
    }
  }

  function openExternalDir(rawPath: string, preferNewTab = true) {
    const p = clean(rawPath)
    if (!p) return
    goto('files')
    edit(false)
    const existing = tabs.find((t) => (t.trail[t.cursor] || '').toLowerCase() === p.toLowerCase())
    if (existing) {
      setActiveTabId(existing.id)
      return
    }
    if (preferNewTab && path) {
      newTab(p)
    } else {
      go(p)
    }
  }

  function pin(p: string) {
    const has = pins.includes(p)
    setPins(has ? pins.filter((v) => v !== p) : [...pins, p])
    notify(has ? '已取消收藏' : '已添加到收藏')
  }

  function jump(i: number) {
    if (i < 0 || i >= trail.length) return
    edit(false)
    goto('files')
    updateTab(activeTab.id, (t) => ({
      ...t,
      cursor: i,
      term: '',
      indexed: false,
      filter: '',
    }))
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

  async function dispatchFileOp(
    sources: string[],
    destDir: string,
    kind: 'copy' | 'move',
    conflict = 'rename',
  ) {
    try {
      await api('start_file_op', { req: { kind, sources, dest_dir: destDir, conflict } })
    } catch (e) {
      notify(String(e))
    }
  }

  async function handleDropIntoDir(sources: string[], destDir: string, kind: 'copy' | 'move') {
    const cleanDest = clean(destDir)
    if (!sources.length || !cleanDest) return
    try {
      const conflicts = await api<ConflictItem[]>('check_conflicts', {
        sources,
        destDir: cleanDest,
      })
      if (conflicts.length) {
        setDropConflicts({ sources, destDir: cleanDest, kind, conflicts })
      } else {
        await dispatchFileOp(sources, cleanDest, kind, 'rename')
      }
    } catch (e) {
      notify(String(e))
    }
  }

  const externalActions = useRef({ openExternalDir, newTab })
  externalActions.current = { openExternalDir, newTab }

  useEffect(() => {
    let disposed = false
    let unlisten: (() => void) | undefined
    async function boot() {
      const off = await listen<{ path: string; newTab?: boolean }>('qixu:open-path', (e) => {
        if (!disposed && e.payload?.path) externalActions.current.openExternalDir(e.payload.path, e.payload.newTab ?? true)
      })
      if (disposed) { off(); return }
      unlisten = off
      const s = await api<System>('places')
      const paths = await api<string[]>('startup_target')
      if (disposed) return
      store(s)
      const fallback = (s.quick.find((d) => d.name === '图片') || s.quick[0] || s.drives[0])?.path
      defaultRootRef.current = fallback || ''
      const initial = paths.length ? paths.map((p) => clean(p)) : fallback ? [fallback] : []
      if (!initial.length) { goto('home'); return }
      const opened = initial.map((p) => makeTab(p))
      setTabs(opened)
      setActiveTabId(opened[opened.length - 1].id)
    }
    boot().catch((e) => die(String(e)))
    api<Progress>('progress').then(progress)
    return () => { disposed = true; unlisten?.() }
  }, [])

  useEffect(() => {
    let unlistenNav: (() => void) | undefined
    let unlistenOp: (() => void) | undefined

    let disposed = false
    listen<{ action: string }>('qixu:navigate-page', (e) => {
      const act = e.payload?.action
      if (act === 'new_tab') {
        externalActions.current.newTab()
      } else if (act === 'settings_integration') {
        setSettingsTab('integration')
        goto('settings')
        bumpIntegration((n) => n + 1)
      }
    }).then((fn) => (disposed ? fn() : (unlistenNav = fn)))

    listen<OpProgress>('qixu:op-progress', (e) => {
      const p = e.payload
      setOpProg(p)
      if (!p.active && p.status !== 'running') {
        update((n) => n + 1)
        if (p.moved?.length) {
          const moved = new Set(p.moved)
          setClipboard((prev) => {
            if (prev?.mode !== 'cut') return prev
            const items = prev.items.filter((item) => !moved.has(item.path))
            return items.length ? { ...prev, items } : null
          })
        }
        if (p.message) notify(p.message)
        window.setTimeout(() => {
          setOpProg((cur) => (cur && !cur.active && cur.id === p.id ? undefined : cur))
        }, 2200)
      }
    }).then((fn) => (disposed ? fn() : (unlistenOp = fn)))

    return () => {
      disposed = true
      unlistenNav?.()
      unlistenOp?.()
    }
  }, [])

  useEffect(() => {
    let disposed = false
    let unlisten: (() => void) | undefined
    listen('qixu:busy', () => {
      if (!disposed) notify('请等待操作完成或取消任务后再退出')
    }).then((fn) => (disposed ? fn() : (unlisten = fn)))
    return () => {
      disposed = true
      unlisten?.()
    }
  }, [])

  // Global pointer drag-and-drop tracker across sidebar, breadcrumbs, and folder tiles.
  useEffect(() => {
    if (!drag) return
    let activeTarget: Element | null = null

    const clearHighlight = () => {
      activeTarget?.classList.remove('dropTarget')
      activeTarget = null
    }

    const onMove = (e: PointerEvent) => {
      setDrag((prev) => (prev ? { ...prev, x: e.clientX, y: e.clientY, copy: e.ctrlKey } : null))
      const el = document.elementFromPoint(e.clientX, e.clientY)?.closest('[data-drop-dir]') || null
      if (el !== activeTarget) {
        clearHighlight()
        if (el) {
          el.classList.add('dropTarget')
          activeTarget = el
        }
      }
    }

    const onUp = (e: PointerEvent) => {
      if (!document.hasFocus()) {
        setDrag(null)
        return
      }
      const targetEl =
        document.elementFromPoint(e.clientX, e.clientY)?.closest('[data-drop-dir]') || null
      const destDir = targetEl?.getAttribute('data-drop-dir') || ''
      clearHighlight()
      const currentDrag = drag
      setDrag(null)
      if (destDir && currentDrag.items.length) {
        const sources = currentDrag.items.map((it) => it.path)
        const kind = e.ctrlKey ? 'copy' : 'move'
        void handleDropIntoDir(sources, destDir, kind)
      }
    }

    window.addEventListener('pointermove', onMove)
    window.addEventListener('pointerup', onUp, { once: true })
    const cancel = () => setDrag(null)
    window.addEventListener('pointercancel', cancel, { once: true })
    window.addEventListener('blur', cancel, { once: true })
    return () => {
      clearHighlight()
      window.removeEventListener('pointermove', onMove)
      window.removeEventListener('pointerup', onUp)
      window.removeEventListener('pointercancel', cancel)
      window.removeEventListener('blur', cancel)
    }
  }, [drag?.items])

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
      if (e.ctrlKey && e.key.toLowerCase() === 't') {
        e.preventDefault()
        newTab()
        return
      }
      if (e.ctrlKey && e.key.toLowerCase() === 'w' && page === 'files' && tabs.length > 1) {
        e.preventDefault()
        closeTab(activeTab.id)
        return
      }
      if (e.ctrlKey && ['l', 'k', 'f', 'o'].includes(e.key.toLowerCase())) {
        e.preventDefault()
        if (e.key.toLowerCase() === 'o') {
          pick()
          return
        }
        goto('files')
        if (e.key.toLowerCase() === 'l') {
          edit(true)
          return
        }
        if (e.key.toLowerCase() === 'k') {
          updateTab(activeTab.id, (t) => ({ ...t, indexed: true }))
        }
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
      data-drop-dir={p}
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
                            data-drop-dir={partial}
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
                  updateTab(activeTab.id, (t) => ({ ...t, indexed: false }))
                  input.current?.focus()
                }}
              >
                当前文件夹 {!indexed && <Check />}
              </button>
              <button
                onClick={() => {
                  goto('files')
                  updateTab(activeTab.id, (t) => ({ ...t, indexed: true }))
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
              onChange={(e) => {
                const v = e.target.value
                updateTab(activeTab.id, (t) => ({ ...t, term: v }))
              }}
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
        {page === 'files' && (
          <div className="tabBar row" role="tablist">
            {tabs.map((t) => {
              const tp = t.trail[t.cursor] || ''
              const title = t.indexed ? '索引搜索' : tp ? name(tp) : '新标签页'
              const isCur = t.id === activeTab.id
              return (
                <div
                  key={t.id}
                  role="tab"
                  aria-selected={isCur}
                  title={tp || title}
                  className={'tabItem row ' + (isCur ? 'active' : '')}
                  onClick={() => {
                    edit(false)
                    setActiveTabId(t.id)
                  }}
                  onMouseDown={(e) => {
                    if (e.button === 1 && tabs.length > 1) {
                      e.preventDefault()
                      closeTab(t.id)
                    }
                  }}
                >
                  <FileTypeIcon file={{ kind: 'folder', ext: '' }} size={15} />
                  <span className="ellipsis">{title}</span>
                  {tabs.length > 1 && (
                    <button
                      className="tabClose"
                      title="关闭标签页 Ctrl+W"
                      onClick={(e) => {
                        e.stopPropagation()
                        closeTab(t.id)
                      }}
                    >
                      <X size={12} />
                    </button>
                  )}
                </div>
              )
            })}
            <button className="tabAdd" title="新建标签页 Ctrl+T" onClick={() => newTab()}>
              <Plus size={15} />
            </button>
          </div>
        )}
        {fatal ? (
          <div className="empty">{fatal}</div>
        ) : page === 'files' ? (
          path ? (
            <Browser
              key={activeTab.id}
              path={path}
              name={name(path)}
              term={term}
              indexed={indexed}
              go={go}
              openTab={(p) => newTab(p)}
              pick={pick}
              notify={notify}
              hidden={hidden}
              hover={hover}
              pin={pin}
              pinned={pins.includes(path)}
              scan={scan}
              reset={reset}
              filter={filter}
              setFilter={(f) => updateTab(activeTab.id, (t) => ({ ...t, filter: f }))}
              version={version}
              bumpVersion={() => update((n) => n + 1)}
              clipboard={clipboard}
              setClipboard={setClipboard}
              onStartDrag={(payload) => setDrag(payload)}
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
            bumpVersion={() => update((n) => n + 1)}
            scanSection={scanSection}
            setScanSection={setScanSection}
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
            settingsTab={settingsTab}
            setSettingsTab={setSettingsTab}
            integrationTick={integrationTick}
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
      {dropConflicts && (
        <Dialog title="目标位置存在同名项目" close={() => setDropConflicts(null)}>
          <p>
            准备{dropConflicts.kind === 'move' ? '移动' : '复制'}到 {dropConflicts.destDir}，发现{' '}
            {dropConflicts.conflicts.length} 个同名冲突：
          </p>
          <div className="conflictList">
            {dropConflicts.conflicts.map((c) => (
              <div className="row" key={c.dst}>
                <b className="ellipsis space">{c.name}</b>
                <small>{c.is_dir ? '文件夹' : format(c.src_bytes)}</small>
              </div>
            ))}
          </div>
          <div className="row end">
            <button className="outline" onClick={() => setDropConflicts(null)}>
              取消
            </button>
            <button
              className="outline"
              onClick={() => {
                const d = dropConflicts
                setDropConflicts(null)
                void dispatchFileOp(d.sources, d.destDir, d.kind, 'skip')
              }}
            >
              跳过冲突
            </button>
            <button
              className="outline"
              onClick={() => {
                const d = dropConflicts
                setDropConflicts(null)
                void dispatchFileOp(d.sources, d.destDir, d.kind, 'rename')
              }}
            >
              自动重命名保留
            </button>
          </div>
        </Dialog>
      )}
      {drag && (
        <div className="dragGhost row" style={{ left: drag.x + 14, top: drag.y + 14 }}>
          <FileTypeIcon file={drag.items[0]} size={18} />
          <span>
            {drag.copy ? '复制到…' : '移动到…'} · {drag.items.length} 项
          </span>
        </div>
      )}
      {opProg && (
        <div className="opCard">
          <div className="row">
            {opProg.active ? (
              <StatusIcon kind="loading" size={16} />
            ) : (
              <StatusIcon kind={opProg.status === 'error' ? 'error' : 'success'} size={16} />
            )}
            <b>{opProg.active ? (opProg.kind === 'move' ? '正在移动' : '正在复制') : opProg.status === 'done' ? '已完成' : opProg.status === 'cancelled' ? '已取消' : '未完成'}</b>
            <small className="space ellipsis">{opProg.current || opProg.message}</small>
            {opProg.active && (
              <button className="outline" onClick={() => api('cancel_file_op')}>
                取消
              </button>
            )}
          </div>
          {opProg.active && (
            <div className="progress">
              <i
                style={{
                  width:
                    (opProg.total_bytes > 0
                      ? (100 * opProg.completed_bytes) / opProg.total_bytes
                      : (100 * opProg.completed_items) / Math.max(1, opProg.total_items)) + '%',
                }}
              />
            </div>
          )}
        </div>
      )}
      {message && <div className="toast">{message}</div>}
    </div>
  )
}
createRoot(document.getElementById('root')!).render(<App />)
