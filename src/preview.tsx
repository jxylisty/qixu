import { useEffect, useState, useRef, lazy, Suspense } from 'react'
import { convertFileSrc } from '@tauri-apps/api/core'
import {
  X,
  ChevronLeft,
  ChevronRight,
  ZoomIn,
  ZoomOut,
  RotateCw,
  FolderOpen,
  Maximize,
  FileWarning,
  ArrowUpRight,
  Play,
  LoaderCircle,
  Copy,
} from 'lucide-react'
import { api, Icon, type Item, format, date, launch, type Notify, kinds, copy } from './core'
const Pdf = lazy(() => import('./pdf'))
const Markdown = lazy(() => import('./markdown'))

// Skip obsolete requests before they reach the Rust decoding pool.
let inflight = 0
const queue: Array<() => void> = []
function pump() {
  while (inflight < 4 && queue.length) queue.shift()?.()
}
function useData(file: Item, mode: string) {
  const key = file.path + '|' + file.mtime + mode
  const [result, set] = useState<{ key: string; url?: string; data?: ArrayBuffer; error?: string }>()
  useEffect(() => {
    if (!mode) return
    let alive = true,
      url = ''
    const start = () => {
      if (!alive) return
      inflight++
      api<ArrayBuffer>('preview', { path: file.path, mode })
        .then((buffer) => {
          if (!alive) return
          const data = buffer instanceof ArrayBuffer ? buffer : new Uint8Array(buffer).buffer
          if (mode === 'text' || mode === 'pdf') set({ key, data })
          else {
            const signature = new Uint8Array(data)[0]
            const type =
              file.ext === 'svg'
                ? 'image/svg+xml'
                : signature === 137
                  ? 'image/png'
                  : signature === 71
                    ? 'image/gif'
                    : signature === 82
                      ? 'image/webp'
                      : signature === 66
                        ? 'image/bmp'
                        : signature === 0 && file.ext === 'avif'
                          ? 'image/avif'
                          : signature === 0
                            ? 'image/x-icon'
                            : 'image/jpeg'
            url = URL.createObjectURL(new Blob([data], { type }))
            set({ key, url })
          }
        })
        .catch((error) => {
          if (alive) set({ key, error: String(error) })
        })
        .finally(() => {
          inflight--
          pump()
        })
    }
    if (mode === 'thumb') queue.push(start)
    else queue.unshift(start)
    pump()
    return () => {
      alive = false
      if (url) URL.revokeObjectURL(url)
    }
  }, [key])
  return result?.key === key ? result : undefined
}
export function Thumb({
  file,
  small = false,
  mode = 'thumb',
}: {
  file: Item
  small?: boolean
  mode?: string
}) {
  const media = ['image', 'video'].includes(file.kind)
  const data = useData(file, media ? mode : '')
  const [bad, fail] = useState(false)
  return (
    <>
      {data?.url && !bad ? (
        <img draggable={false} src={data.url} alt="" onError={() => fail(true)} />
      ) : (
        <Icon file={file} size={small ? 23 : mode === 'hover' ? 84 : 61} />
      )}
      {file.kind === 'video' && !small && (
        <span className="play">
          <Play size={12} fill="currentColor" /> {file.ext.toUpperCase()}
        </span>
      )}
    </>
  )
}
export function Detail({
  file,
  open,
  close,
  notify,
}: {
  file: Item
  open: () => void
  close: () => void
  notify: Notify
}) {
  return (
    <aside className="detail">
      <div className="row">
        <b>详细信息</b>
        <span className="space" />
        <button className="icon" onClick={close}>
          <X />
        </button>
      </div>
      <button className="detailPic" onClick={open} key={file.path}>
        <Thumb file={file} mode="hover" />
      </button>
      <h3>{file.name}</h3>
      <dl>
        <dt>类型</dt>
        <dd>
          {file.ext.toUpperCase()} {kinds[file.kind][0]}
        </dd>
        {file.kind !== 'folder' && (
          <>
            <dt>大小</dt>
            <dd>{format(file.bytes)}</dd>
          </>
        )}
        <dt>修改时间</dt>
        <dd>{date(file.mtime)}</dd>
        <dt>完整路径</dt>
        <dd className="select">{file.path}</dd>
      </dl>
      <button className="outline" onClick={() => copy(file.path, notify)}>
        <Copy />
        复制路径
      </button>
      <button className="outline" onClick={() => launch(file.path, true, notify)}>
        <FolderOpen />
        在资源管理器中显示
      </button>
    </aside>
  )
}
function Player({ file }: { file: Item }) {
  const [url, set] = useState(''),
    [error, fail] = useState(false)
  useEffect(() => {
    api<string>('stream', { path: file.path })
      .then((p) => set(convertFileSrc(p)))
      .catch(() => fail(true))
  }, [file.path])
  if (error)
    return (
      <div className="absent">
        <div className="poster">
          <Thumb file={file} mode="hover" />
        </div>
        当前系统不支持此编码，可用默认程序打开
      </div>
    )
  if (!url) return <LoaderCircle className="spin" />
  return file.kind === 'video' ? (
    <video controls autoPlay src={url} onError={() => fail(true)} />
  ) : (
    <audio autoPlay controls src={url} onError={() => fail(true)} />
  )
}
function Content({ file, zoom, angle }: { file: Item; zoom: number; angle: number }) {
  const text =
    file.kind === 'code' ||
    ['txt', 'md', 'markdown', 'csv', 'log', 'tsv', 'srt', 'ass', 'conf'].includes(file.ext)
  const mode = text ? 'text' : file.ext === 'pdf' ? 'pdf' : file.kind === 'image' ? 'full' : ''
  const data = useData(file, mode)
  const [bad, fail] = useState(false)
  const pan = useRef<{ x: number; y: number; l: number; t: number } | null>(null)
  if (['video', 'audio'].includes(file.kind)) return <Player file={file} />
  if (!mode || data?.error || bad)
    return (
      <div className="absent">
        <FileWarning size={50} />
        {data?.error || '此文件暂不支持直接预览'}
      </div>
    )
  if (!data) return <LoaderCircle className="spin" />
  if (mode === 'full')
    return (
      <div
        className="pan"
        style={{ cursor: zoom > 1 ? 'grab' : 'auto' }}
        onPointerDown={(e) => {
          const el = e.currentTarget
          el.setPointerCapture(e.pointerId)
          pan.current = { x: e.clientX, y: e.clientY, l: el.scrollLeft, t: el.scrollTop }
        }}
        onPointerMove={(e) => {
          const p = pan.current
          if (p && e.buttons) {
            e.currentTarget.scrollLeft = p.l + p.x - e.clientX
            e.currentTarget.scrollTop = p.t + p.y - e.clientY
          }
        }}
        onPointerUp={() => (pan.current = null)}
      >
        <div style={{ width: zoom * 100 + '%', height: zoom * 100 + '%' }}>
          <img
            src={data.url}
            draggable={false}
            style={{ transform: 'rotate(' + angle + 'deg)', maxWidth: angle % 180 ? '75%' : '100%' }}
            onError={() => fail(true)}
            alt={file.name}
          />
        </div>
      </div>
    )
  if (mode === 'pdf') return <Pdf data={data.data!} />
  const raw = new Uint8Array(data.data!)
  let str = new TextDecoder(raw[0] === 255 && raw[1] === 254 ? 'utf-16le' : 'utf-8').decode(raw)
  if (str.includes('�')) str = new TextDecoder('gb18030').decode(raw)
  return (
    <article className="paper select">
      {file.bytes > raw.length && <p>仅预览前 512 KB</p>}
      {['md', 'markdown'].includes(file.ext) ? <Markdown text={str} /> : <pre>{str}</pre>}
    </article>
  )
}
export function Viewer({
  file,
  close,
  prev,
  next,
  notify,
}: {
  file: Item
  close: () => void
  prev?: () => void
  next?: () => void
  notify: Notify
}) {
  const [zoom, setZoom] = useState(1),
    [angle, rotate] = useState(0)
  const change = (n: number) => setZoom((v) => Math.min(6, Math.max(1, Math.round((v + n) * 10) / 10)))
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.target instanceof HTMLInputElement) return
      if (e.key === 'Escape' || e.key === ' ') {
        e.preventDefault()
        close()
      }
      if (e.key === 'ArrowLeft') prev?.()
      if (e.key === 'ArrowRight') next?.()
    }
    window.addEventListener('keydown', key)
    return () => window.removeEventListener('keydown', key)
  }, [prev, next, close])
  return (
    <div className="viewer" role="dialog">
      <div className="viewerTop row" data-tauri-drag-region>
        <Icon file={file} size={20} />
        <b className="ellipsis">{file.name}</b>
        <span>{file.bytes >= 0 ? format(file.bytes) : ''}</span>
        <span className="space" data-tauri-drag-region />
        <button className="flat" onClick={() => launch(file.path, true, notify)}>
          <FolderOpen />
          定位
        </button>
        {['doc', 'audio', 'video', 'image'].includes(file.kind) && (
          <button className="flat" onClick={() => launch(file.path, false, notify)}>
            <ArrowUpRight />
            系统打开
          </button>
        )}
        <button className="icon" title="关闭预览 Esc" onClick={close}>
          <X />
        </button>
      </div>
      <div
        className="stage"
        onWheel={(e) => {
          if (file.kind === 'image') change(e.deltaY < 0 ? 0.2 : -0.2)
        }}
      >
        <Suspense fallback={<LoaderCircle className="spin" />}>
          <Content file={file} zoom={zoom} angle={angle} />
        </Suspense>
      </div>
      {prev && (
        <button className="circle prev" title="上一项 ←" onClick={prev}>
          <ChevronLeft />
        </button>
      )}
      {next && (
        <button className="circle next" title="下一项 →" onClick={next}>
          <ChevronRight />
        </button>
      )}
      <div className="viewerBottom row">
        {file.kind === 'image' && (
          <>
            <button title="缩小" onClick={() => change(-0.3)}>
              <ZoomOut />
            </button>
            <span>{Math.round(zoom * 100)}%</span>
            <button title="放大" onClick={() => change(0.3)}>
              <ZoomIn />
            </button>
            <button
              title="适应窗口"
              onClick={() => {
                setZoom(1)
                rotate(0)
              }}
            >
              <Maximize />
            </button>
            <button title="旋转" onClick={() => rotate((v) => v + 90)}>
              <RotateCw />
            </button>
          </>
        )}
      </div>
    </div>
  )
}
