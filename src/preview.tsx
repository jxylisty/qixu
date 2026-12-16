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
  ArrowUpRight,
  Play,
  LoaderCircle,
  Copy,
} from 'lucide-react'
import { api, Icon, type Item, format, date, launch, type Notify, kinds, copy, virtual } from './core'
import { EmptyPreviewIcon } from './icons'
const Pdf = lazy(() => import('./pdf'))
const Markdown = lazy(() => import('./markdown'))

type PreviewData = { key: string; url?: string; data?: ArrayBuffer; error?: string }
type Request = {
  listeners: Set<(data: PreviewData) => void>
  result?: PreviewData
  run: () => void
}

// A visible tile and the pane share one thumbnail and one object URL.
let inflight = 0
const queue: Request[] = []
const thumbs = new Map<string, Request>()
function pump() {
  while (inflight < 4 && queue.length) queue.shift()?.run()
}
function makeRequest(file: Item, mode: string, key: string): Request {
  const req: Request = {
    listeners: new Set(),
    run: async () => {
      inflight++
      try {
        const buffer = await api<ArrayBuffer>('preview', { path: file.path, mode })
        if (!req.listeners.size) return
        const data = buffer instanceof ArrayBuffer ? buffer : new Uint8Array(buffer).buffer
        if (mode.startsWith('text') || mode.startsWith('pdf')) req.result = { key, data }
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
          req.result = { key, url: URL.createObjectURL(new Blob([data], { type })) }
        }
      } catch (error) {
        req.result = { key, error: String(error) }
      } finally {
        if (req.result) for (const update of req.listeners) update(req.result)
        inflight--
        pump()
      }
    },
  }
  return req
}
function useData(file: Item, mode: string, pane = false) {
  const key = [file.path, file.mtime, file.bytes, mode].join('|')
  const [result, set] = useState<PreviewData>()
  useEffect(() => {
    if (!mode) return
    const existing = thumbs.get(key)
    const req = existing || makeRequest(file, mode, key)
    req.listeners.add(set)
    if (!existing) {
      if (mode === 'thumb') thumbs.set(key, req)
      if (mode === 'thumb' && !pane) queue.push(req)
      else queue.unshift(req)
    } else if (req.result) set(req.result)
    else if (pane) {
      const i = queue.indexOf(req)
      if (i > 0) {
        queue.splice(i, 1)
        queue.unshift(req)
      }
    }
    pump()
    return () => {
      req.listeners.delete(set)
      if (req.listeners.size) return
      thumbs.delete(key)
      const i = queue.indexOf(req)
      if (i >= 0) queue.splice(i, 1)
      if (req.result?.url) URL.revokeObjectURL(req.result.url)
    }
  }, [key, pane])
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
  const media = file.kind === 'image' || (file.kind === 'video' && !virtual(file.path))
  const data = useData(file, media ? mode : '')
  const [bad, fail] = useState(false)
  return (
    <>
      {data?.url && !bad ? (
        <img draggable={false} src={data.url} alt="" onError={() => fail(true)} />
      ) : (
        <Icon file={file} size={small ? 26 : mode === 'hover' ? 84 : 56} />
      )}
      {file.kind === 'video' && !small && (
        <span className="play">
          <Play size={12} fill="currentColor" /> {file.ext.toUpperCase()}
        </span>
      )}
    </>
  )
}
export function PreviewPane({
  file,
  open,
  close,
  notify,
  suspended,
}: {
  file?: Item
  open: () => void
  close: () => void
  notify: Notify
  suspended: boolean
}) {
  const [resolution, measure] = useState('')
  const [ready, setReady] = useState(false)
  useEffect(() => {
    if (!file || suspended) return
    let active = true
    // Don't start a PDF worker or probe every image during a key repeat.
    const timer = window.setTimeout(() => {
      setReady(true)
      if (file.kind === 'image' && file.ext !== 'svg' && !virtual(file.path)) {
        api<[number, number]>('dimensions', { path: file.path })
          .then(([w, h]) => {
            if (active) measure(w + ' × ' + h)
          })
          .catch(() => {})
      }
    }, 85)
    return () => {
      active = false
      clearTimeout(timer)
    }
  }, [file, suspended])
  const folder = file?.kind === 'folder'
  return (
    <aside className="previewPane" aria-label="预览侧栏">
      <div className="row paneHeader">
        <b className="space ellipsis" title={file?.name}>
          {file?.name || '文件预览'}
        </b>
        {file && !folder && (
          <button className="icon" onClick={open} title="全屏查看 · 空格">
            <Maximize />
          </button>
        )}
        <button className="icon" onClick={close} title="关闭侧栏">
          <X />
        </button>
      </div>
      {!file ? (
        <div className="paneEmpty">
          <EmptyPreviewIcon />
          <b>选择文件以预览</b>
          <small>支持图片、视频、音频、PDF 与代码文本</small>
        </div>
      ) : (
        <>
          <div className="paneStage">
            {!suspended && (
              <Suspense fallback={<LoaderCircle className="spin" />}>
                {ready || file.kind === 'image' || file.kind === 'video' || folder ? (
                  <Content file={file} pane measure={measure} />
                ) : (
                  <LoaderCircle className="spin" />
                )}
              </Suspense>
            )}
          </div>
          <dl>
            <dt>类型</dt>
            <dd className="row">
              <i className="kindDot" style={{ background: kinds[file.kind][2] }} />
              <span>
                {file.ext ? file.ext.toUpperCase() + ' · ' : ''}
                {kinds[file.kind][0]}
              </span>
            </dd>
            {!folder && (
              <>
                <dt>大小</dt>
                <dd>{format(file.bytes)}</dd>
              </>
            )}
            {resolution && (
              <>
                <dt>分辨率</dt>
                <dd>{resolution}</dd>
              </>
            )}
            {virtual(file.path) && file.note && <><dt>压缩</dt><dd>{file.note}</dd></>}
            <dt>修改时间</dt>
            <dd>{date(file.mtime)}</dd>
            <dt>完整路径</dt>
            <dd className="select panePath" title={file.path}>
              {file.path}
            </dd>
          </dl>
          <div className="paneActions row">
            {!virtual(file.path) && <button
              className="outline"
              onClick={() => launch(file.path, false, notify)}
              title="使用系统程序打开"
            >
              <ArrowUpRight />
              系统打开
            </button>}
            <button className="icon" onClick={() => copy(file.path, notify)} title="复制路径">
              <Copy />
            </button>
            {!virtual(file.path) && <button
              className="icon"
              onClick={() => launch(file.path, true, notify)}
              title="在资源管理器中定位"
            >
              <FolderOpen />
            </button>}
          </div>
        </>
      )}
    </aside>
  )
}
type Measure = (value: string) => void
function Player({ file, pane, measure }: { file: Item; pane: boolean; measure?: Measure }) {
  const video = file.kind === 'video'
  const [playing, start] = useState(!pane)
  const [url, set] = useState(''),
    [error, fail] = useState(false)
  const cover = useData(file, pane && video && !playing ? 'thumb' : '', pane)
  const [coverError, hideCover] = useState(false)
  useEffect(() => {
    if (video && !playing) return
    let active = true
    api<string>('stream', { path: file.path })
      .then((p) => {
        if (active) set(convertFileSrc(p))
      })
      .catch(() => {
        if (active) fail(true)
      })
    return () => {
      active = false
    }
  }, [file.path, video, playing])
  const player = useRef<HTMLMediaElement | null>(null)
  useEffect(() => {
    const media = player.current
    return () => {
      if (!media) return
      media.pause()
      media.removeAttribute('src')
      media.load()
    }
  }, [url, error])
  if (error)
    return (
      <div className="absent">
        {video && !pane && (
          <div className="poster">
            <Thumb file={file} mode="hover" />
          </div>
        )}
        当前系统不支持此编码，可用默认程序打开
      </div>
    )
  if (video && !playing)
    return (
      <button className="panePoster" title="在侧栏播放视频" onClick={() => start(true)}>
        {cover?.url && !coverError ? (
          <img src={cover.url} alt="" onError={() => hideCover(true)} />
        ) : (
          <Icon file={file} size={72} />
        )}
        <span>
          <Play size={19} fill="currentColor" />
          播放
        </span>
      </button>
    )
  if (!url) return <LoaderCircle className="spin" />
  if (video)
    return (
      <video
        ref={(el) => {
          player.current = el
        }}
        controls
        autoPlay={playing}
        playsInline
        src={url}
        onLoadedMetadata={(e) => {
          const v = e.currentTarget
          if (v.videoWidth) measure?.(v.videoWidth + ' × ' + v.videoHeight)
        }}
        onError={() => fail(true)}
      />
    )
  return (
    <div className="audioPlayer">
      {pane && (
        <>
          <Icon file={file} size={62} />
          <b>{file.name}</b>
        </>
      )}
      <audio
        ref={(el) => {
          player.current = el
        }}
        controls
        autoPlay={!pane}
        preload={pane ? 'none' : 'metadata'}
        src={url}
        onError={() => fail(true)}
      />
    </div>
  )
}
function Content({
  file,
  zoom = 1,
  angle = 0,
  pane = false,
  measure,
}: {
  file: Item
  zoom?: number
  angle?: number
  pane?: boolean
  measure?: Measure
}) {
  const text =
    file.kind === 'code' ||
    ['txt', 'md', 'markdown', 'csv', 'log', 'tsv', 'srt', 'ass', 'conf'].includes(file.ext)
  const mode = text
    ? pane
      ? 'text-pane'
      : 'text'
    : file.ext === 'pdf'
      ? pane
        ? 'pdf-pane'
        : 'pdf'
      : file.kind === 'image'
        ? pane
          ? 'thumb'
          : 'full'
        : ''
  const data = useData(file, mode, pane)
  const [bad, fail] = useState(false)
  const pan = useRef<{ x: number; y: number; l: number; t: number } | null>(null)
  if (!virtual(file.path) && ['video', 'audio'].includes(file.kind)) return <Player file={file} pane={pane} measure={measure} />
  if (file.kind === 'folder') return <Icon file={file} size={80} />
  if (!mode || data?.error || bad)
    return (
      <div className="absent">
        <Icon file={file} size={54} />
        <b>{file.ext.toUpperCase() || '文件'}</b>
        {data?.error || '此文件暂不支持直接预览'}
      </div>
    )
  if (!data) return <LoaderCircle className="spin" />
  if (mode === 'thumb')
    return <img alt={file.name} draggable={false} src={data.url} onError={() => fail(true)} />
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
  if (file.ext === 'pdf') return <Pdf data={data.data!} pane={pane} />
  const raw = new Uint8Array(data.data!)
  let str = new TextDecoder(raw[0] === 255 && raw[1] === 254 ? 'utf-16le' : 'utf-8').decode(raw)
  if (str.includes('�')) str = new TextDecoder('gb18030').decode(raw)
  return (
    <article className="paper select">
      {file.bytes > raw.length && <p>仅预览前 {format(raw.length)}</p>}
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
        {!virtual(file.path) && <button className="flat" onClick={() => launch(file.path, true, notify)}>
          <FolderOpen />
          定位
        </button>}
        {!virtual(file.path) && ['doc', 'audio', 'video', 'image'].includes(file.kind) && (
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
