import { useEffect, useRef, useState, type CSSProperties } from 'react'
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
} from 'lucide-react'
import { FolderPlus, Pencil } from 'lucide-react'
import { StatusIcon } from './icons'
import {
  api,
  Dialog,
  Menu,
  usePref,
  useSize,
  useDelay,
  format,
  count,
  date,
  kinds,
  leaf,
  copy,
  launch,
  type Notify,
  type Item,
} from './core'
import { PreviewPane, Thumb, Viewer } from './preview'

type Chunk = { path: string; count: number; counts: Record<string, number>; items: Item[]; errors: number }
type Props = {
  path: string
  name: string
  term: string
  indexed: boolean
  go: (path: string) => void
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
}
const labels: Record<string, string> = { name: '名称', kind: '类型', bytes: '大小', mtime: '修改时间' }
const modes = {
  grid: ['网格', LayoutGrid],
  list: ['列表', List],
  gallery: ['图库 · 仅图片', GalleryHorizontal],
} as const
export default function Browser(p: Props) {
  const { path, term, indexed, notify } = p
  const [mode, view] = usePref<keyof typeof modes>('view', 'grid')
  const [sort, setSort] = usePref('sort', 'name'),
    [desc, setDesc] = usePref('desc', false)
  const [pane, setPane] = usePref('previewPane', true),
    [width, setWidth] = usePref('width', 185)
  const [revision, refresh] = useState(0)
  const [naming, rename] = useState<Item | 'new' | null>(null),
    [saving, save] = useState(false)
  async function submit(name: string) {
    if (!naming || saving) return
    save(true)
    try {
      const create = naming === 'new'
      await api('name_entry', { path: create ? path : naming.path, name, create })
      rename(null)
      refresh((n) => n + 1)
      if (create) {
        p.reset()
        if (mode === 'gallery') view('grid')
      }
      notify(create ? '文件夹已创建' : '已重命名，已索引目录可重新扫描以更新记录')
    } catch (err) {
      notify(String(err))
    } finally {
      save(false)
    }
  }
  const filter = mode === 'gallery' ? 'image' : p.filter
  const query = {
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
  const [pos, scroll] = useState(0),
    [selected, select] = useState(-1),
    [show, preview] = useState(false)
  const [ctx, menu] = useState<{ x: number; y: number; file: Item } | null>(null)
  const [hover, over] = useState<{ x: number; y: number; file: Item } | null>(null)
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
  const file = at(selected)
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
              .filter((i) => i !== 0 && i !== Math.floor(selected / 120))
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
    select(-1)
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
    if (selected >= 0) load(Math.floor(selected / 120))
  }, [first, start, end, selected, key, error])
  useEffect(() => {
    if (!ctx) return
    const close = () => menu(null)
    window.addEventListener('pointerdown', close)
    return () => window.removeEventListener('pointerdown', close)
  }, [ctx])
  function focus(idx: number) {
    if (idx < 0 || idx >= total) return
    select(idx)
    leave()
    const top = Math.floor(idx / columns) * height
    if (top < pos) box.el?.scrollTo(0, top)
    else if (top + height > pos + box.height) box.el?.scrollTo(0, top + height - box.height)
  }
  function open(item: Item, i: number) {
    leave()
    if (item.kind === 'folder') {
      p.go(item.path)
      return
    }
    select(i)
    preview(true)
    menu(null)
  }
  function step(dir: number) {
    let i = selected + dir
    while (i >= 0 && i < total && at(i)?.kind === 'folder') i += dir
    if (i >= 0 && i < total) focus(i)
  }
  useEffect(() => {
    function keydown(e: KeyboardEvent) {
      if (e.target instanceof HTMLInputElement || document.querySelector('.shade')) return
      if (e.target instanceof HTMLMediaElement && e.key !== 'Escape') return
      if (e.key === 'Escape') {
        menu(null)
        if (!file) preview(false)
      }
      if (show || e.altKey) return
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
          open(file, selected)
        }
        return
      }
      const delta: Record<string, number> = {
        ArrowLeft: -1,
        ArrowRight: 1,
        ArrowUp: -columns,
        ArrowDown: columns,
        Home: -selected,
        End: total - 1 - selected,
      }
      if (e.key in delta) {
        e.preventDefault()
        focus(selected < 0 ? 0 : Math.min(total - 1, Math.max(0, selected + delta[e.key])))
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
  const shown = visible.slice(0, box.width < 760 ? 2 : 4)
  const rest = visible.slice(shown.length)
  const current = typeButton('')
  function typeButton(k: string) {
    return (
      <button key={k} className={filter === k ? 'chosen' : ''} onClick={() => p.setFilter(k)}>
        {k && <i className="kindDot" style={{ background: kinds[k][2] }} />}
        {k ? kinds[k][0] : '全部'}
        {k && counts[k] != null && <small>{count(counts[k])}</small>}
      </button>
    )
  }
  const direction = desc ? <ArrowDownWideNarrow /> : <ArrowUpNarrowWide />
  return (
    <>
      <div className="heading row">
        <h1 className="ellipsis" title={path}>
          {indexed ? '索引搜索' : p.name}
        </h1>
        {first && <span className="counter">{count(total)} 项</span>}
        {!indexed && (
          <button
            className={'icon pin ' + (p.pinned ? 'starred' : '')}
            title={p.pinned ? '取消收藏' : '收藏当前文件夹'}
            onClick={() => p.pin(path)}
          >
            <Star fill={p.pinned ? 'currentColor' : 'none'} />
          </button>
        )}
        <span className="space" />
        {!indexed && (
          <button className="icon" title="新建文件夹 Ctrl+Shift+N" onClick={() => rename('new')}>
            <FolderPlus />
          </button>
        )}
        {!indexed && (
          <button className="outline" onClick={() => p.scan(path)}>
            <ScanSearch />
            扫描此处
          </button>
        )}
        <button className="primary" onClick={p.pick}>
          <FolderOpen />
          打开文件夹
        </button>
      </div>
      <div className="row tools">
        <div className="tabs">
          {gallery ? (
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
        <button title="刷新 F5" className="icon" onClick={() => refresh(revision + 1)}>
          <RefreshCw />
        </button>
        <Menu
          label={
            <>
              {direction}
              {labels[sort]}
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
        <section className="fileArea">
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
              if (e.target === e.currentTarget) select(-1)
            }}
          >
            {error ? (
              <div className="empty">
                <FolderSearch />
                <h3>无法读取目录</h3>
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
                  if (e.target === e.currentTarget) select(-1)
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
                  return (
                    <div
                      key={f.path}
                      style={style}
                      role="option"
                      aria-selected={selected === i}
                      className={
                        'entry ' +
                        (list ? 'listLine' : gallery ? 'gallery' : 'grid') +
                        (selected === i ? ' selected' : '')
                      }
                      onClick={() => {
                        select(i)
                        leave()
                      }}
                      onDoubleClick={() => open(f, i)}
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
                        select(i)
                        menu({
                          x: Math.min(e.clientX, innerWidth - 216),
                          y: Math.min(e.clientY, innerHeight - 260),
                          file: f,
                        })
                      }}
                    >
                      <div className={'thumb ' + f.kind}>
                        <Thumb file={f} small={list} />
                      </div>
                      <div className="fileName" title={f.path}>
                        <div className="ellipsis">{f.name}</div>
                        {(indexed || gallery) && (
                          <small className="ellipsis">{indexed ? f.path : format(f.bytes)}</small>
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
                        !indexed && (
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
        {pane && (
          <PreviewPane
            key={file ? file.path + '|' + file.mtime : 'empty'}
            file={file}
            suspended={show}
            open={() => file && open(file, selected)}
            close={() => setPane(false)}
            notify={notify}
          />
        )}
      </div>
      <footer className="row">
        <span>
          {selected >= 0 && file
            ? '已选中 1 项' + (file.kind !== 'folder' ? '  ·  ' + format(file.bytes) : '')
            : indexed
              ? '正在浏览已索引的文件'
              : '双击打开  ·  空格预览  ·  方向键切换'}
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
          <button onClick={() => open(ctx.file, selected)}>
            <Eye />
            {ctx.file.kind === 'folder' ? '打开文件夹' : '快速预览'}
          </button>
          {ctx.file.kind === 'folder' ? (
            <>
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
          <button onClick={() => setPane(true)}>
            <PanelRight />
            在侧栏预览
          </button>
          <hr />
          {!indexed && (
            <button onClick={() => rename(ctx.file)}>
              <Pencil />
              重命名
            </button>
          )}
          <button onClick={() => copy(ctx.file.path, notify)}>
            <Copy />
            复制路径
          </button>
          <button onClick={() => launch(ctx.file.path, true, notify)}>
            <FolderSearch />
            在资源管理器中显示
          </button>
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
      {show && file && file.kind !== 'folder' && (
        <Viewer
          key={file.path}
          file={file}
          close={() => preview(false)}
          prev={selected > 0 && at(selected - 1)?.kind !== 'folder' ? () => step(-1) : undefined}
          next={selected < total - 1 ? () => step(1) : undefined}
          notify={notify}
        />
      )}
    </>
  )
}
