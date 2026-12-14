import { invoke } from '@tauri-apps/api/core'
import { useEffect, useState, type ReactNode } from 'react'
import {
  File,
  FileText,
  Image,
  Film,
  Music2,
  FileCode2,
  FileArchive,
  Package,
  Folder,
  HardDrive,
  Monitor,
  House,
  Download,
  Clapperboard,
  X,
  ChevronDown,
} from 'lucide-react'
import { FileTypeIcon } from './icons'

export const api = invoke
export type Item = {
  path: string
  name: string
  kind: string
  ext: string
  mtime: number
  bytes: number
  note?: string
}
export type Place = { name: string; path: string }
export type Drive = { path: string; total: number; free: number }
export type System = { quick: Place[]; drives: Drive[]; ffmpeg: boolean }
export type Group = { kind: string; count: number; bytes: number }
export type Root = { path: string; last: number; complete: boolean; errors: number; skipped: number }
export type Summary = {
  roots: Root[]
  groups: Group[]
  dups: number
  saved: number
  empty: number
  old: number
  similar: number
  projects: number
  temporary: number
  copies: number
}
export type Progress = {
  phase: string
  root: string
  files: number
  folders: number
  bytes: number
  current: string
  updated: number
  errors: number
  skipped: number
  total: number
  processed: number
  message: string
}
export type Options = { duplicates: boolean; images: boolean; skip: string }
export const active = (p?: Progress) => ['walk', 'hash', 'images'].includes(p?.phase || '')
export const kinds: Record<string, [string, typeof File, string]> = {
  folder: ['文件夹', Folder, '#d98a1f'],
  image: ['图片', Image, '#0f8a6e'],
  video: ['视频', Film, '#624ce0'],
  doc: ['文档', FileText, '#2563be'],
  audio: ['音频', Music2, '#ce3d6b'],
  code: ['代码', FileCode2, '#0e7c94'],
  archive: ['压缩包', FileArchive, '#a66d1a'],
  app: ['安装包与程序', Package, '#4b5e80'],
  other: ['其他', File, '#607073'],
}
export const known: Record<string, typeof File> = {
  主目录: House,
  桌面: Monitor,
  下载: Download,
  文档: FileText,
  图片: Image,
  视频: Clapperboard,
  音乐: Music2,
  磁盘: HardDrive,
}
export function format(n: number = 0) {
  if (!n) return '0 B'
  const i = Math.min(5, Math.floor(Math.log(n) / Math.log(1024)))
  return Number((n / 1024 ** i).toFixed(i ? 1 : 0)) + ' ' + ['B', 'KB', 'MB', 'GB', 'TB', 'PB'][i]
}
export function date(v: number, short = false) {
  if (!v) return '—'
  const d = new Date(v / 1e6),
    pad = (n: number) => String(n).padStart(2, '0')
  return (
    d.getFullYear() +
    '/' +
    pad(d.getMonth() + 1) +
    '/' +
    pad(d.getDate()) +
    (short ? '' : '  ' + pad(d.getHours()) + ':' + pad(d.getMinutes()))
  )
}
export const count = (n = 0) => n.toLocaleString('zh-CN')
export const leaf = (p: string) => p.split('\\').filter(Boolean).pop() || p
export function parent(p: string) {
  const i = p.lastIndexOf('\\')
  return i <= 2 ? p.slice(0, 3) : p.slice(0, i)
}
export const clean = (p: string) =>
  p
    .trim()
    .replace(/^"|"$/g, '')
    .replaceAll('/', '\\')
    .replace(/^([a-zA-Z]:)\\?$/, '$1\\')
    .replace(/(.{3,})\\$/, '$1')
export function usePref<T>(key: string, defaultValue: T): [T, (v: T) => void] {
  const [value, set] = useState<T>(() => {
    try {
      return JSON.parse(localStorage.getItem(key) ?? 'null') ?? defaultValue
    } catch {
      return defaultValue
    }
  })
  return [
    value,
    (v) => {
      localStorage.setItem(key, JSON.stringify(v))
      set(v)
    },
  ]
}
export function useDelay<T>(value: T, time: number) {
  const [delayed, set] = useState(value)
  useEffect(() => {
    const id = setTimeout(() => set(value), time)
    return () => clearTimeout(id)
  }, [value, time])
  return delayed
}
export function Icon({ file, size = 40 }: { file: Item; size?: number }) {
  return <FileTypeIcon file={file} size={size} />
}
export function Menu({
  label,
  children,
  iconOnly = false,
  title,
}: {
  label: ReactNode
  children: ReactNode
  iconOnly?: boolean
  title?: string
}) {
  const [open, set] = useState(false)
  return (
    <div
      className="menu"
      onBlur={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget)) set(false)
      }}
      onKeyDown={(e) => {
        if (e.key === 'Escape') set(false)
      }}
    >
      <button title={title} className={iconOnly ? 'icon' : 'flat'} onClick={() => set(!open)}>
        {label}
        {!iconOnly && <ChevronDown size={13} />}
      </button>
      {open && (
        <div className="popover" onClick={() => set(false)}>
          {children}
        </div>
      )}
    </div>
  )
}
export function Dialog({
  title,
  children,
  close,
}: {
  title: string
  children: ReactNode
  close: () => void
}) {
  useEffect(() => {
    const fn = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !document.querySelector('.viewer')) close()
    }
    window.addEventListener('keydown', fn)
    return () => window.removeEventListener('keydown', fn)
  }, [close])
  return (
    <div
      className="shade"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) close()
      }}
    >
      <section role="dialog" className="dialog">
        <div className="row">
          <h2>{title}</h2>
          <span className="space" />
          <button className="icon" onClick={close}>
            <X />
          </button>
        </div>
        {children}
      </section>
    </div>
  )
}
export type Notify = (msg: string) => void
export function launch(path: string, reveal: boolean, notify: Notify) {
  api('launch', { path, reveal }).catch((e) => notify(String(e)))
}
export function copy(path: string, notify: Notify) {
  navigator.clipboard
    .writeText(path)
    .then(() => notify('路径已复制'))
    .catch(() => notify('无法访问剪贴板'))
}
export function useSize() {
  const [el, ref] = useState<HTMLDivElement | null>(null)
  const [size, set] = useState({ width: 0, height: 0 })
  useEffect(() => {
    if (!el) return
    const o = new ResizeObserver(() => set({ width: el.clientWidth, height: el.clientHeight }))
    o.observe(el)
    return () => o.disconnect()
  }, [el])
  return { ref, el, ...size }
}
