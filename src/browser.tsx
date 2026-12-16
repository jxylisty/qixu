import { createPortal } from 'react-dom'
import { ArchiveTools } from './archive'
import { FolderCover } from './covers'
import { useEffect, useRef, useState, type CSSProperties } from 'react'
import { getCurrentWindow } from '@tauri-apps/api/window'
import {
  GalleryHorizontal,
  Check,
  LayoutGrid,
  List,
  ArrowDownWideNarrow,
  ArrowUpNarrowWide,
  PanelRight,
  RefreshCw,
  FolderOpen,
  Star,
  SearchX,
  Copy,
  ArrowUpRight,
  ScanSearch,
  Eye,
  FolderSearch,
  Image as ImageIcon,
  FolderPlus,
  Pencil,
  Scissors,
  ClipboardPaste,
  Trash2,
  History,
  Undo2,
  ExternalLink,
} from 'lucide-react'
import {
  api,
  virtual,
  Dialog,
  Menu,
  usePref,
  useSize,
  useDelay,
  format,
  count,
  date,
  kinds,
  copy,
  launch,
  type Notify,
  type Item,
  type ConflictItem,
  type OpRecord,
  type ClipboardState,
  type DragPayload,
} from './core'
import { StatusIcon } from './icons'
import { PreviewPane, Thumb, Viewer } from './preview'

type Chunk = { path: string; count: number; counts: Record<string, number>; items: Item[]; errors: number }
type Props = {
  focused: boolean
  split: boolean
  panel: number
  previewHost: HTMLDivElement | null
  dualPreview: boolean
  setDualPreview: (v: boolean) => void
  covers: string
  coverVersion: number
  invalidateCovers: () => void
  path: string
  name: string
  term: string
  indexed: boolean
  go: (path: string) => void
  openTab: (path: string) => void
  pick: () => void
  notify: Notify
  hidden: boolean
  hover: boolean
  pin: (path: string) => void
  pinned: boolean
  scan: (path: string) => void
  reset: () => void
  filter: string
  setFilter: (s: string) => void
  version: number
  bumpVersion: () => void
  clipboard: ClipboardState | null
  setClipboard: (c: ClipboardState | null | ((current: ClipboardState | null) => ClipboardState | null)) => void
  onStartDrag: (payload: DragPayload) => void
}
const labels: Record<string, string> = { name: '名称', kind: '类型', bytes: '大小', mtime: '修改时间' }
const modes = {
  grid: ['网格', LayoutGrid],
  list: ['列表', List],
  gallery: ['图库 · 仅图片', GalleryHorizontal],
} as const

export default function Browser(p: Props) {
  const { path, term, indexed, notify, clipboard, setClipboard } = p
  const [mode, view] = usePref<keyof typeof modes>('view', 'grid')
  const [sort, setSort] = usePref('sort', 'name'),
    [desc, setDesc] = usePref('desc', false)
  const archive = !indexed && virtual(path)
  const [singlePreview, setSinglePreview] = usePref('previewPane', true)
  const pane = p.split ? p.dualPreview : singlePreview
  const setPane = p.split ? p.setDualPreview : setSinglePreview
  const area = useRef<HTMLElement>(null)
  const [width, setWidth] = usePref('width', 185)
  const [revision, refresh] = useState(0)
  const [naming, rename] = useState<Item | 'new' | null>(null),
    [saving, save] = useState(false)

  const [selectedSet, setSelectedSet] = useState<Set<number>>(() => new Set()),
    [anchor, setAnchor] = useState(-1),
    [activeIdx, setActiveIdx] = useState(-1)
  const [show, preview] = useState(false)
  const [ctx, menu] = useState<{ x: number; y: number; file: Item } | null>(null)
  const [hover, over] = useState<{ x: number; y: number; file: Item } | null>(null)
  const [dropOver, setDropOver] = useState(false)
  const [conflicts, setConflicts] = useState<{
    sources: string[]
    destDir: string
    kind: 'copy' | 'move'
    items: ConflictItem[]
  } | null>(null)
  const [historyOpen, setHistoryOpen] = useState(false),
    [historyItems, setHistoryItems] = useState<OpRecord[]>([])
  const [deleteConfirm, setDeleteConfirm] = useState<Item[] | null>(null)

  async function submit(name: string) {
    if (!naming || saving) return
    save(true)
    try {
      const create = naming === 'new'
      await api('name_entry', { path: create ? path : naming.path, name, create })
      rename(null)
      refresh((n) => n + 1)
      p.bumpVersion()
      if (create) {
        p.reset()
        if (mode === 'gallery') view('grid')
      }
      notify(create ? '文件夹已创建' : '已重命名，已索引目录已同步')
    } catch (err) {
      notify(String(err))
    } finally {
      save(false)
    }
  }

  const filter = mode === 'gallery' ? 'image' : p.filter
  const query = {
    panel: p.panel,
    path,
    term: useDelay(term, 160),
    indexed,
    hidden: p.hidden,
    filter,
    sort,
    desc,
    revision: revision + p.version,
  }
  const key = JSON.stringify(query)
  const [chunks, put] = useState<Map<number, Chunk>>(new Map())
  const [error, fail] = useState('')
  const [pos, scroll] = useState(0)
  const timer = useRef(0),
    generation = useRef(0),
    waiting = useRef(new Set<number>())
  const box = useSize()
  const first = chunks.get(0),
    total = first?.count || 0
  const list = mode === 'list',
    gallery = mode === 'gallery'
  const gap = gallery ? 5 : 16
  const columns = list ? 1 : Math.max(1, Math.floor((box.width + gap) / (width + gap)))
  const cell = (box.width - gap * (columns - 1)) / columns
  const height = list ? 49 : gallery ? Math.round(cell * 0.86) + gap : Math.round(cell * 0.73) + 73
  const start = Math.max(0, Math.floor(pos / height) - 1) * columns,
    end = Math.min(total, (Math.ceil((pos + box.height) / height) + 1) * columns)
  const at = (index: number) => chunks.get(Math.floor(index / 120))?.items[index % 120]
  const file = at(activeIdx)

  const selectedItems = (): Item[] => {
    const indices = [...selectedSet].sort((a, b) => a - b)
    const resolved = indices.map(at)
    if (indices.length) return resolved.every((x): x is Item => !!x) ? resolved : []
    return file ? [file] : []
  }

  async function resolveSelection(): Promise<Item[] | null> {
    const indices = [...selectedSet].sort((a, b) => a - b)
    if (indices.length > 5000) { notify('一次最多操作 5000 项，请缩小选择范围。'); return null }
    const token = generation.current
    const pages = [...new Set(indices.map((i) => Math.floor(i / 120)))].filter((n) => !chunks.has(n))
    try {
      const loaded: Chunk[] = []
      for (const page of pages) {
        if (generation.current !== token) return null
        loaded.push(await api<Chunk>('browse', { query: { ...query, offset: page * 120 } }))
      }
      if (generation.current !== token) return null
      const pageMap = new Map(pages.map((page, i) => [page, loaded[i]]))
      const items = indices.map((i) => (chunks.get(Math.floor(i / 120)) || pageMap.get(Math.floor(i / 120)))?.items[i % 120])
      if (items.some((item) => !item)) { notify('所选项目未能完整加载，操作已取消。'); return null }
      return items as Item[]
    } catch (e) { notify(`无法读取完整选择，操作已取消：${String(e)}`); return null }
  }

  function clearSelection() {
    setSelectedSet(new Set())
    setAnchor(-1)
    setActiveIdx(-1)
  }

  function selectSingle(idx: number) {
    setSelectedSet(idx >= 0 ? new Set([idx]) : new Set())
    setAnchor(idx)
    setActiveIdx(idx)
  }

  function handleEntryClick(e: React.MouseEvent, idx: number) {
    leave()
    if (e.shiftKey && anchor >= 0) {
      const lo = Math.min(anchor, idx)
      const hi = Math.max(anchor, idx)
      const next = e.ctrlKey ? new Set(selectedSet) : new Set<number>()
      if (hi - lo + 1 > 5000) { notify('一次最多选择 5000 项。'); return }
      for (let i = lo; i <= hi; i++) next.add(i)
      setSelectedSet(next)
      setActiveIdx(idx)
      return
    }
    if (e.ctrlKey) {
      const next = new Set(selectedSet)
      if (next.has(idx)) next.delete(idx)
      else next.add(idx)
      setSelectedSet(next)
      setAnchor(idx)
      setActiveIdx(next.has(idx) ? idx : [...next][next.size - 1] ?? -1)
      return
    }
    selectSingle(idx)
  }

  function load(page: number) {
    if (page < 0 || chunks.has(page) || waiting.current.has(page)) return
    const token = generation.current
    waiting.current.add(page)
    api<Chunk>('browse', { query: { ...query, offset: page * 120 } })
      .then((r) => {
        if (token !== generation.current) return
        put((prev) => {
          const map = new Map(prev)
          if (map.size >= 8) {
            const old = [...map.keys()]
              .filter((i) => i !== 0 && i !== Math.floor(Math.max(0, activeIdx) / 120))
              .sort((a, b) => Math.abs(b - page) - Math.abs(a - page))[0]
            map.delete(old)
          }
          map.set(page, r)
          return map
        })
      })
      .catch((e) => {
        if (token === generation.current) fail(String(e))
      })
      .finally(() => {
        if (token === generation.current) waiting.current.delete(page)
      })
  }

  function leave() {
    clearTimeout(timer.current)
    over(null)
  }

  useEffect(() => {
    generation.current++
    waiting.current = new Set()
    put(new Map())
    fail('')
    clearSelection()
    preview(false)
    leave()
    menu(null)
    box.el?.scrollTo(0, 0)
    scroll(0)
    return () => {
      generation.current++
      clearTimeout(timer.current)
    }
  }, [key])

  useEffect(() => {
    if (error) return
    if (!first) {
      load(0)
      return
    }
    for (let page = Math.floor(start / 120); page <= Math.floor((end - 1) / 120); page++) load(page)
    if (activeIdx >= 0) load(Math.floor(activeIdx / 120))
  }, [first, start, end, activeIdx, key, error])

  useEffect(() => {
    if (!ctx) return
    const close = () => menu(null)
    window.addEventListener('pointerdown', close)
    return () => window.removeEventListener('pointerdown', close)
  }, [ctx])

  // External OS drag-and-drop into current folder.
  useEffect(() => {
    if (indexed || archive) return
    let unlisten: (() => void) | undefined
    let disposed = false
    getCurrentWindow()
      .onDragDropEvent((event) => {
        if (disposed) return
        if (event.payload.type !== 'leave' && p.split) {
          const { x, y } = event.payload.position
          const el = document.elementFromPoint(x / devicePixelRatio, y / devicePixelRatio)
          if (!area.current?.closest('.filePanel')?.contains(el)) { setDropOver(false); return }
        }
        if (event.payload.type === 'enter' || event.payload.type === 'over') {
          setDropOver(true)
        } else if (event.payload.type === 'leave') {
          setDropOver(false)
        } else if (event.payload.type === 'drop') {
          setDropOver(false)
          const paths = event.payload.paths || []
          if (!disposed && paths.length) {
            void runFileTransfer(paths, path, 'copy')
          }
        }
      })
      .then((fn) => (disposed ? fn() : (unlisten = fn)))
    return () => {
      disposed = true
      unlisten?.()
    }
  }, [path, indexed, p.split])

  function focus(idx: number) {
    if (idx < 0 || idx >= total) return
    selectSingle(idx)
    leave()
    const top = Math.floor(idx / columns) * height
    if (top < pos) box.el?.scrollTo(0, top)
    else if (top + height > pos + box.height) box.el?.scrollTo(0, top + height - box.height)
  }

  function open(item: Item, i: number) {
    leave()
    if (item.ext === 'zip' && !virtual(item.path)) {
      p.go(item.path + '!/')
      return
    }
    if (item.kind === 'folder') {
      p.go(item.path)
      return
    }
    selectSingle(i)
    preview(true)
    menu(null)
  }

  function step(dir: number) {
    let i = activeIdx + dir
    while (i >= 0 && i < total && at(i)?.kind === 'folder') i += dir
    if (i >= 0 && i < total) focus(i)
  }

  async function runFileTransfer(sources: string[], destDir: string, kind: 'copy' | 'move') {
    try {
      const found = await api<ConflictItem[]>('check_conflicts', { sources, destDir })
      if (found.length) {
        setConflicts({ sources, destDir, kind, items: found })
      } else {
        await startFileTransfer(sources, destDir, kind, 'rename')
      }
    } catch (err) {
      notify(String(err))
    }
  }

  async function startFileTransfer(sources: string[], destDir: string, kind: 'copy' | 'move', conflict: 'skip' | 'rename') {
    await api<string>('start_file_op', { req: { kind, sources, dest_dir: destDir, conflict } })
  }

  async function copyOrCut(modeChoice: 'copy' | 'cut', supplied?: Item[]) {
    const items = supplied || await resolveSelection()
    if (!items?.length) return
    setClipboard({ mode: modeChoice, items })
    notify((modeChoice === 'cut' ? '已剪切 ' : '已复制 ') + items.length + ' 项')
  }

  async function pasteHere(destDir = path) {
    if (indexed || archive || !clipboard?.items.length) return
    const sources = clipboard.items.map((it) => it.path)
    const kind = clipboard.mode === 'cut' ? 'move' : 'copy'
    await runFileTransfer(sources, destDir, kind)
  }

  async function trashSelected(explicit?: Item[]) {
    const items = explicit || selectedItems()
    if (!items.length) return
    try {
      const rec = await api<OpRecord>('trash_items', { paths: items.map((i) => i.path) })
      clearSelection()
      refresh((n) => n + 1)
      p.bumpVersion()
      notify(rec.summary)
    } catch (err) {
      notify(String(err))
    }
  }

  async function requestTrash(explicit?: Item[]) {
    const items = explicit || await resolveSelection()
    if (items?.length) setDeleteConfirm(items)
  }

  async function undoLast(id?: string) {
    try {
      const rec = await api<OpRecord>('undo_op', { id: id ?? null })
      refresh((n) => n + 1)
      p.bumpVersion()
      if (historyOpen) {
        api<OpRecord[]>('op_history').then(setHistoryItems).catch(() => {})
      }
      notify('已撤销：' + rec.summary)
    } catch (err) {
      notify(String(err))
    }
  }

  function openHistory() {
    setHistoryOpen(true)
    api<OpRecord[]>('op_history')
      .then(setHistoryItems)
      .catch((e) => notify(String(e)))
  }

  useEffect(() => {
    if (!p.focused) return
    function keydown(e: KeyboardEvent) {
      if (e.ctrlKey && e.shiftKey && ['ArrowLeft', 'ArrowRight'].includes(e.key)) return
      if (e.target instanceof HTMLInputElement || document.querySelector('.shade,.viewer')) return
      if (archive && (['Delete', 'F2'].includes(e.key) || (e.ctrlKey && ['x', 'c', 'v', 'z', 'n'].includes(e.key.toLowerCase())))) {
        e.preventDefault()
        notify('ZIP 为只读，请使用「提取」')
        return
      }
      if (e.target instanceof HTMLMediaElement && e.key !== 'Escape') return
      if (e.key === 'Escape') {
        menu(null)
        if (!file) preview(false)
        else if (!show) clearSelection()
      }
      if (show || e.altKey) return

      if (e.ctrlKey && e.key.toLowerCase() === 'a') {
        e.preventDefault()
        const cap = Math.min(total, 5000)
        if (total > cap) notify('已选择前 5000 项，列表总数超出上限。')
        const all = new Set<number>()
        for (let i = 0; i < cap; i++) all.add(i)
        setSelectedSet(all)
        if (cap > 0 && activeIdx < 0) setActiveIdx(0)
        return
      }
      if (e.ctrlKey && e.key.toLowerCase() === 'c') {
        e.preventDefault()
        void copyOrCut('copy')
        return
      }
      if (e.ctrlKey && e.key.toLowerCase() === 'x') {
        e.preventDefault()
        void copyOrCut('cut')
        return
      }
      if (e.ctrlKey && e.key.toLowerCase() === 'v') {
        if (!indexed && clipboard?.items.length) {
          e.preventDefault()
          void pasteHere()
        }
        return
      }
      if (e.ctrlKey && e.key.toLowerCase() === 'z') {
        e.preventDefault()
        void undoLast()
        return
      }
      if (e.key === 'Delete') {
        e.preventDefault()
        void requestTrash()
        return
      }
      if (!indexed && e.key === 'F2' && file) {
        e.preventDefault()
        leave()
        rename(file)
      }
      if (!indexed && e.ctrlKey && e.shiftKey && e.key.toLowerCase() === 'n') {
        e.preventDefault()
        leave()
        rename('new')
      }
      if (e.key === 'F5') {
        e.preventDefault()
        refresh((v) => v + 1)
      }
      if (e.key === 'Enter' || e.key === ' ') {
        if (file) {
          e.preventDefault()
          open(file, activeIdx)
        }
        return
      }
      const delta: Record<string, number> = {
        ArrowLeft: -1,
        ArrowRight: 1,
        ArrowUp: -columns,
        ArrowDown: columns,
        Home: -Math.max(0, activeIdx),
        End: total - 1 - Math.max(0, activeIdx),
      }
      if (e.key in delta) {
        e.preventDefault()
        focus(activeIdx < 0 ? 0 : Math.min(total - 1, Math.max(0, activeIdx + delta[e.key])))
      }
    }
    window.addEventListener('keydown', keydown)
    return () => window.removeEventListener('keydown', keydown)
  })

  function sorting(k: string) {
    if (sort === k) setDesc(!desc)
    else {
      setSort(k)
      setDesc(k === 'bytes' || k === 'mtime')
    }
  }

  const counts = first?.counts || {}
  const visible = Object.keys(kinds).filter((k) => indexed || !!counts[k] || filter === k)
  const shown = visible.slice(0, p.split ? 0 : box.width < 760 ? 2 : 4)
  const rest = visible.slice(shown.length)
  const current = typeButton('')

  function typeButton(k: string) {
    return (
      <button key={k} className={filter === k ? 'chosen' : ''} onClick={() => { if (gallery) view('grid'); p.setFilter(k) }}>
        {k && <i className="kindDot" style={{ background: kinds[k][2] }} />}
        {k ? kinds[k][0] : '全部'}
        {k && counts[k] != null && <small>{count(counts[k])}</small>}
      </button>
    )
  }

  const direction = desc ? <ArrowDownWideNarrow /> : <ArrowUpNarrowWide />
  const cutPaths = new Set(clipboard?.mode === 'cut' ? clipboard.items.map((x) => x.path) : [])
  const selList = selectedItems()
  const selBytes = selList.reduce((acc, it) => acc + (it.kind === 'folder' ? 0 : it.bytes), 0)

  const previewPane = pane && (!p.split || p.focused) && (
          <PreviewPane
            key={file ? file.path + '|' + file.mtime : 'empty'}
            file={file}
            suspended={show}
            open={() => file && open(file, activeIdx)}
            close={() => setPane(false)}
            notify={notify}
          />
  )

  async function setCover(file: Item, automatic: boolean) {
    try {
      if (await api<boolean>('set_folder_cover', { path: file.path, automatic })) {
        p.invalidateCovers()
        notify(automatic ? '已恢复自动封面' : p.covers === 'off' ? '封面已保存，当前展示已关闭' : '已设置封面')
      }
    } catch (e) { notify(String(e)) }
  }

  return (
    <>
      <div className="heading row">
        <h1 className="ellipsis" title={path}>
          {indexed ? '索引搜索' : p.name}
        </h1>
        {first && <span className="counter">{count(total)} 项</span>}
        {!indexed && !archive && (
          <button
            className={'icon pin ' + (p.pinned ? 'starred' : '')}
            title={p.pinned ? '取消收藏' : '收藏当前文件夹'}
            onClick={() => p.pin(path)}
          >
            <Star fill={p.pinned ? 'currentColor' : 'none'} />
          </button>
        )}
        <span className="space" />
        {archive && <ArchiveTools path={path} go={p.go} count={selectedSet.size} resolve={resolveSelection} notify={notify} />}
        {!archive && <button className="icon" title="最近操作记录与撤销 (Ctrl+Z)" onClick={openHistory}>
          <History />
        </button>}
        {!indexed && !archive && (
          <button className="icon" title="新建文件夹 Ctrl+Shift+N" onClick={() => rename('new')}>
            <FolderPlus />
          </button>
        )}
        {!indexed && !archive && (
          <button className="outline scanHere" title="扫描此处" onClick={() => p.scan(path)}>
            <ScanSearch />
            <span>扫描此处</span>
          </button>
        )}
        <button className="primary pickHere" title="打开文件夹" onClick={p.pick}>
          <FolderOpen />
          <span>打开文件夹</span>
        </button>
      </div>
      <div className="row tools">
        <div className="tabs">
          {p.split ? (
            <Menu title="类型筛选" label={gallery ? '图库' : filter ? kinds[filter][0] : '全部'}>
              {current}
              {visible.map(typeButton)}
            </Menu>
          ) : gallery ? (
            <span className="row">
              <ImageIcon size={16} />
              图片图库
            </span>
          ) : (
            <>
              {current}
              {shown.map(typeButton)}
              {!!rest.length && (
                <Menu label={rest.includes(filter) ? kinds[filter][0] : '更多'}>
                  {rest.map(typeButton)}
                </Menu>
              )}
            </>
          )}
        </div>
        <span className="space" />
        {clipboard && !indexed && !archive && (
          <button
            className="flat"
            title={`粘贴 ${clipboard.items.length} 项 (Ctrl+V)`}
            onClick={() => pasteHere()}
          >
            <ClipboardPaste />
            {!p.split && <span>粘贴 ({clipboard.items.length})</span>}
          </button>
        )}
        <button title="刷新 F5" className="icon" onClick={() => refresh(revision + 1)}>
          <RefreshCw />
        </button>
        <Menu
          iconOnly={p.split} title="排序"
          label={
            <>
              {direction}
              {!p.split && labels[sort]}
            </>
          }
        >
          {Object.keys(labels).map((k) => (
            <button onClick={() => sorting(k)} key={k}>
              {labels[k]}
              {sort === k && <Check />}
            </button>
          ))}
          <hr />
          {['升序', '降序'].map((v, i) => (
            <button key={v} onClick={() => setDesc(!!i)}>
              {v}
              {desc === !!i && <Check />}
            </button>
          ))}
        </Menu>
        <div className="switch">
          {(Object.keys(modes) as (keyof typeof modes)[]).map((k) => {
            const [name, Glyph] = modes[k]
            return (
              <button
                key={k}
                title={name}
                className={mode === k ? 'on' : ''}
                onClick={() => {
                  view(k)
                  if (mode === 'gallery') p.setFilter('')
                  box.el?.scrollTo(0, 0)
                }}
              >
                <Glyph />
              </button>
            )
          })}
        </div>
        <button
          title={pane ? '关闭预览侧栏' : '打开预览侧栏'}
          aria-pressed={pane}
          className={'icon ' + (pane ? 'tinted' : '')}
          onClick={() => {
            leave()
            setPane(!pane)
          }}
        >
          <PanelRight />
        </button>
      </div>
      <div className="browserBody">
        <section ref={area} data-drop-dir={!indexed && !archive && p.split ? path : undefined} className={'fileArea ' + (dropOver ? 'dropOver' : '')}>
          {list && (
            <div className="listLine listHead">
              {['name', 'kind', 'bytes', 'mtime'].map((k) => (
                <button key={k} onClick={() => sorting(k)}>
                  {labels[k]}
                  {sort === k && direction}
                </button>
              ))}
            </div>
          )}
          <div
            className="fileScroll"
            ref={box.ref}
            onScroll={(e) => {
              scroll(e.currentTarget.scrollTop)
              leave()
              menu(null)
            }}
            onClick={(e) => {
              if (e.target === e.currentTarget) clearSelection()
            }}
          >
            {error ? (
              <div className="empty">
                <FolderSearch />
                <h3>{archive ? '无法读取 ZIP' : '无法读取目录'}</h3>
                <p>{error}</p>
                <button className="outline" onClick={p.pick}>
                  选择其他文件夹
                </button>
              </div>
            ) : !first ? (
              <div className="empty">
                <StatusIcon kind="loading" size={28} />
                读取中…
              </div>
            ) : !total ? (
              <div className="empty">
                <SearchX />
                <h3>
                  {indexed
                    ? '索引中没有匹配项'
                    : gallery
                      ? '此处没有可显示的图片'
                      : term || filter
                        ? '没有匹配的文件'
                        : '文件夹为空'}
                </h3>
                <p>
                  {indexed
                    ? '可前往「资产扫描」添加目录，或切换搜索范围。'
                    : gallery
                      ? '切换为网格或列表，浏览其他文件。'
                      : '试试其他目录或筛选条件。'}
                </p>
                {(term || filter || indexed) && (
                  <button
                    className="outline"
                    onClick={() => {
                      p.reset()
                      view('grid')
                    }}
                  >
                    返回全部文件
                  </button>
                )}
              </div>
            ) : (
              <div
                style={{ height: Math.ceil(total / columns) * height, position: 'relative' }}
                onClick={(e) => {
                  if (e.target === e.currentTarget) clearSelection()
                }}
              >
                {Array.from({ length: Math.max(0, end - start) }, (_, n) => {
                  const i = start + n,
                    f = at(i)
                  const style = {
                    width: cell,
                    height: height - (list ? 0 : gap),
                    top: Math.floor(i / columns) * height,
                    left: (i % columns) * (cell + gap),
                  }
                  if (!f) return <div className="skeleton" key={i} style={style} />
                  const isSel = selectedSet.has(i)
                  const isCut = cutPaths.has(f.path)
                  return (
                    <div
                      key={f.path}
                      style={style}
                      role="option"
                      aria-selected={isSel}
                      data-drop-dir={!archive && f.kind === 'folder' ? f.path : undefined}
                      className={
                        'entry ' +
                        (list ? 'listLine' : gallery ? 'gallery' : 'grid') +
                        (isSel ? ' selected' : '') +
                        (isCut ? ' cutting' : '')
                      }
                      onClick={(e) => handleEntryClick(e, i)}
                      onDoubleClick={() => open(f, i)}
                      onPointerDown={(e) => {
                        if (e.button !== 0 || indexed || archive) return
                        const sx = e.clientX,
                          sy = e.clientY
                        const dragItems = selectedSet.has(i) ? selectedItems() : [f]
                        const onMove = (ev: PointerEvent) => {
                          if (!(ev.buttons & 1)) return cleanup()
                          if (Math.hypot(ev.clientX - sx, ev.clientY - sy) > 6) {
                            cleanup()
                            leave()
                            p.onStartDrag({
                              items: dragItems.length ? dragItems : [f],
                              count: dragItems.length || selectedSet.size,
                              pending: dragItems.length ? undefined : resolveSelection(),
                              x: ev.clientX,
                              y: ev.clientY,
                              copy: ev.ctrlKey,
                            })
                          }
                        }
                        const cleanup = () => {
                          window.removeEventListener('pointermove', onMove)
                          window.removeEventListener('pointerup', cleanup)
                          window.removeEventListener('pointercancel', cleanup)
                          window.removeEventListener('blur', cleanup)
                        }
                        window.addEventListener('pointermove', onMove)
                        window.addEventListener('pointerup', cleanup, { once: true })
                        window.addEventListener('pointercancel', cleanup, { once: true })
                        window.addEventListener('blur', cleanup, { once: true })
                      }}
                      onMouseEnter={(e) => {
                        if (pane || !p.hover || show || ctx || !['image', 'video'].includes(f.kind)) return
                        const r = e.currentTarget.getBoundingClientRect()
                        timer.current = window.setTimeout(
                          () =>
                            over({
                              file: f,
                              x: r.right + 420 < innerWidth ? r.right + 10 : Math.max(8, r.left - 415),
                              y: Math.max(10, Math.min(innerHeight - 350, r.top - 55)),
                            }),
                          460,
                        )
                      }}
                      onMouseLeave={leave}
                      onContextMenu={(e) => {
                        e.preventDefault()
                        leave()
                        if (!selectedSet.has(i)) selectSingle(i)
                        menu({
                          x: Math.min(e.clientX, innerWidth - 216),
                          y: Math.max(5, Math.min(e.clientY, innerHeight - 500)),
                          file: f,
                        })
                      }}
                    >
                      <div className={'thumb ' + f.kind}>
                        {f.kind === 'folder' && !archive && p.covers !== 'off'
                          ? <FolderCover file={f} small={list} style={p.covers} revision={p.coverVersion} />
                          : <Thumb file={f} small={list} />}
                      </div>
                      <div className="fileName" title={f.path}>
                        <div className="ellipsis">{f.name}</div>
                        {(indexed || gallery || (archive && term)) && (
                          <small className="ellipsis">{indexed || archive ? f.path : format(f.bytes)}</small>
                        )}
                      </div>
                      {list ? (
                        <>
                          <span className="extCell">
                            <span
                              className="extBadge"
                              style={{ '--ext-color': kinds[f.kind]?.[2] } as CSSProperties}
                            >
                              {f.ext.toUpperCase() || kinds[f.kind][0]}
                            </span>
                          </span>
                          <span>{f.kind === 'folder' && !indexed ? '—' : format(f.bytes)}</span>
                          <span>{date(f.mtime)}</span>
                        </>
                      ) : (
                        !gallery &&
                        !indexed && !(archive && term) && (
                          <div className="fileMeta">
                            {f.kind === 'folder'
                              ? '文件夹'
                              : (f.ext.toUpperCase() || '文件') + '  ·  ' + format(f.bytes)}
                          </div>
                        )
                      )}
                    </div>
                  )
                })}
              </div>
            )}
          </div>
        </section>
        {p.split ? (p.previewHost && createPortal(previewPane, p.previewHost)) : previewPane}
      </div>
      <footer className="row">
        <span>
          {selectedSet.size > 0
            ? `已选中 ${selectedSet.size} 项` + (selBytes > 0 ? '  ·  ' + format(selBytes) : '')
            : indexed
              ? '正在浏览已索引的文件'
              : archive ? 'ZIP · 只读' : p.split ? '拖动移动 · Ctrl 复制' : 'Ctrl/Shift 多选  ·  拖拽移动（按 Ctrl 复制）  ·  Del 移至回收站'}
        </span>
        {!!first?.errors && <span>跳过 {first.errors} 项</span>}
        <span className="space" />
        {!list && (
          <>
            <LayoutGrid size={13} />
            <input
              type="range"
              aria-label="缩略图大小"
              min={128}
              max={350}
              value={width}
              onChange={(e) => setWidth(+e.target.value)}
            />
            <LayoutGrid size={18} />
          </>
        )}
      </footer>
      {hover && !show && !pane && (
        <div className="hover" style={{ left: hover.x, top: hover.y }}>
          <div>
            <Thumb key={hover.file.path} file={hover.file} mode="hover" />
          </div>
          <b className="ellipsis">{hover.file.name}</b>
          <span>{format(hover.file.bytes)}</span>
        </div>
      )}
      {ctx && (
        <div
          className="popover context"
          style={{ left: ctx.x, top: ctx.y }}
          onPointerDown={(e) => e.stopPropagation()}
          onClick={() => menu(null)}
        >
          <button onClick={() => open(ctx.file, activeIdx)}>
            <Eye />
            {ctx.file.kind === 'folder' ? '打开文件夹' : !archive && ctx.file.ext === 'zip' ? '浏览 ZIP' : '快速预览'}
          </button>
          {ctx.file.kind === 'folder' && (
            <button onClick={() => p.openTab(ctx.file.path)}>
              <ExternalLink />
              在新标签页中打开
            </button>
          )}
          {!archive && <>
          {ctx.file.kind === 'folder' ? (
            <>
              <button onClick={() => setCover(ctx.file, false)}><ImageIcon />选择封面图片</button>
              <button onClick={() => setCover(ctx.file, true)}><RefreshCw />恢复自动封面</button>
              <button onClick={() => p.pin(ctx.file.path)}>
                <Star />
                切换收藏
              </button>
              <button onClick={() => p.scan(ctx.file.path)}>
                <ScanSearch />
                扫描文件夹
              </button>
            </>
          ) : (
            ['doc', 'audio', 'video', 'image'].includes(ctx.file.kind) && (
              <button onClick={() => launch(ctx.file.path, false, notify)}>
                <ArrowUpRight />
                系统打开
              </button>
            )
          )}
          </>}
          <button onClick={() => setPane(true)}>
            <PanelRight />
            在侧栏预览
          </button>
          <hr />
          {!archive && <>
          <button onClick={() => copyOrCut('copy')}>
            <Copy />
            复制 ({selectedSet.size || 1})
          </button>
          <button onClick={() => copyOrCut('cut')}>
            <Scissors />
            剪切 ({selectedSet.size || 1})
          </button>
          {!indexed && clipboard && (
            <button onClick={() => pasteHere(ctx.file.kind === 'folder' ? ctx.file.path : path)}>
              <ClipboardPaste />
              {ctx.file.kind === 'folder' ? '粘贴到此文件夹' : '粘贴到当前目录'}
            </button>
          )}
          {!indexed && !archive && (
            <button onClick={() => rename(ctx.file)}>
              <Pencil />
              重命名
            </button>
          )}
          <button onClick={() => requestTrash()}>
            <Trash2 />
            移至回收站
          </button>
          <hr />
          </>}
          <button onClick={() => copy(ctx.file.path, notify)}>
            <Copy />
            复制路径
          </button>
          {!archive && <button onClick={() => launch(ctx.file.path, true, notify)}>
            <FolderSearch />
            在资源管理器中显示
          </button>}
        </div>
      )}
      {naming && (
        <Dialog title={naming === 'new' ? '新建文件夹' : '重命名'} close={() => rename(null)}>
          <form
            onSubmit={(e) => {
              e.preventDefault()
              submit(String(new FormData(e.currentTarget).get('name')))
            }}
          >
            <input
              name="name"
              required
              autoFocus
              style={{ width: '100%', marginTop: 18 }}
              defaultValue={naming === 'new' ? '新建文件夹' : naming.name}
              onFocus={(e) => {
                const input = e.currentTarget
                input.setSelectionRange(
                  0,
                  naming !== 'new' && naming.ext
                    ? input.value.length - naming.ext.length - 1
                    : input.value.length,
                )
              }}
            />
            <div className="row end">
              <button type="button" className="outline" onClick={() => rename(null)}>
                取消
              </button>
              <button type="submit" className="primary" disabled={saving}>
                {naming === 'new' ? '创建' : '确认重命名'}
              </button>
            </div>
          </form>
        </Dialog>
      )}
      {conflicts && (
        <Dialog title="目标位置存在同名项目" close={() => setConflicts(null)}>
          <p>
            准备{conflicts.kind === 'move' ? '移动' : '复制'}到 {conflicts.destDir}，发现{' '}
            {conflicts.items.length} 个同名冲突：
          </p>
          <div className="conflictList">
            {conflicts.items.map((c) => (
              <div className="row" key={c.dst}>
                <b className="ellipsis space">{c.name}</b>
                <small>{c.is_dir ? '文件夹' : format(c.src_bytes)}</small>
              </div>
            ))}
          </div>
          <div className="row end">
            <button className="outline" onClick={() => setConflicts(null)}>
              取消
            </button>
            <button
              className="outline"
              onClick={() => {
                const c = conflicts
                setConflicts(null)
                void startFileTransfer(c.sources, c.destDir, c.kind, 'skip').catch((e) => notify(String(e)))
              }}
            >
              跳过冲突
            </button>
            <button
              className="primary"
              onClick={() => {
                const c = conflicts
                setConflicts(null)
                void startFileTransfer(c.sources, c.destDir, c.kind, 'rename').catch((e) => notify(String(e)))
              }}
            >
              自动重命名保留
            </button>
          </div>
        </Dialog>
      )}
      {deleteConfirm && (
        <Dialog title="移至回收站" close={() => setDeleteConfirm(null)}>
          <p>确定将选中的 {deleteConfirm.length} 项移至 Windows 回收站吗？</p>
          <div className="row end">
            <button className="outline" onClick={() => setDeleteConfirm(null)}>取消</button>
            <button className="primary" onClick={() => { const items = deleteConfirm; setDeleteConfirm(null); void trashSelected(items) }}>移至回收站</button>
          </div>
        </Dialog>
      )}
      {historyOpen && (
        <Dialog title="最近文件操作记录" close={() => setHistoryOpen(false)}>
          <div className="row" style={{ marginTop: 10, marginBottom: 8 }}>
            <small>支持撤销复制、移动、重命名与新建目录；已删除项目可在回收站中还原。</small>
            <span className="space" />
            <button
              className="outline"
              onClick={() => api('open_recycle_bin').catch((e) => notify(String(e)))}
            >
              <Trash2 />
              打开回收站
            </button>
          </div>
          <div className="resultScroll">
            {!historyItems.length ? (
              <p>本次会话尚无文件操作记录。</p>
            ) : (
              historyItems.map((rec) => (
                <div className="historyRow row" key={rec.id}>
                  <div className="space">
                    <b className="ellipsis">{rec.summary}</b>
                    <small>{rec.note || date(rec.timestamp)}</small>
                  </div>
                  {rec.undone ? (
                    <span className="tag">已撤销</span>
                  ) : rec.reversible && rec.status === 'done' ? (
                    <button className="outline" onClick={() => void undoLast(rec.id)}>
                      <Undo2 />
                      撤销
                    </button>
                  ) : (
                    <span className="tag">{rec.kind === 'trash' ? '回收站' : rec.status}</span>
                  )}
                </div>
              ))
            )}
          </div>
        </Dialog>
      )}
      {show && file && file.kind !== 'folder' && (
        <Viewer
          key={file.path}
          file={file}
          close={() => preview(false)}
          prev={activeIdx > 0 && at(activeIdx - 1)?.kind !== 'folder' ? () => step(-1) : undefined}
          next={activeIdx < total - 1 ? () => step(1) : undefined}
          notify={notify}
        />
      )}
    </>
  )
}
