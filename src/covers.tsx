import { useEffect, useState } from 'react'
import { api, Icon, leaf, type Item } from './core'
import { Thumb } from './preview'

type Cover = { images: string[]; badge: string; manual: boolean; version: string }
// Only mounted (virtualized) tiles can enter the queue. Coalesce both panels.
type Job = { path: string; subscribers: Set<(value: Cover) => void> }
const jobs = new Map<string, Job>()
const pending: Job[] = []
let running = 0
function drain() {
  while (running < 3 && pending.length) {
    const job = pending.shift()!
    if (!job.subscribers.size) continue
    running++
    api<Cover>('folder_cover', { path: job.path, refresh: false })
      .then(value => job.subscribers.forEach(fn => fn(value)))
      .catch(() => {}) // unreadable folders keep their ordinary icon
      .finally(() => {
        if (jobs.get(job.path) === job) jobs.delete(job.path)
        running--
        drain()
      })
  }
}

export function FolderCover({ file, style, revision, small }: {
  file: Item; style: string; revision: number; small: boolean
}) {
  const [cover, set] = useState<Cover>()
  useEffect(() => {
    let job: Job | undefined
    const timer = window.setTimeout(() => {
      job = jobs.get(file.path)
      if (!job) {
        job = { path: file.path, subscribers: new Set() }
        jobs.set(file.path, job)
        pending.push(job)
      }
      job.subscribers.add(set)
      drain()
    }, 85)
    return () => {
      clearTimeout(timer)
      if (!job) return
      job.subscribers.delete(set)
      if (!job.subscribers.size && jobs.get(file.path) === job) jobs.delete(file.path)
    }
  }, [file.path, file.mtime, revision])
  if (!cover || (!cover.images.length && !cover.badge)) return <Icon file={file} size={small ? 26 : 56} />
  const images = cover.images.slice(0, style === 'single' || small ? 1 : 2)
  return <div className={'folderArt' + (images.length === 2 ? ' pair' : '')}
    title={cover.manual ? '手动封面' : cover.badge || '自动封面'}>
    <svg viewBox="0 0 120 96" aria-hidden="true">
      <path fill="#DFA045" d="M4 20Q4 12 12 12H42Q46 12 50 17L56 23H108Q116 23 116 31V80Q116 88 108 88H12Q4 88 4 80Z" />
      <path fill="#F6C673" d="M4 34Q4 27 12 27H108Q116 27 116 35V80Q116 88 108 88H12Q4 88 4 80Z" />
    </svg>
    {images.map((path, i) => {
      const ext = path.split('.').pop()!.toLowerCase()
      const kind = /^(mp4|mkv|mov|avi|wmv|flv|webm|m4v|mts|m2ts|mpg|mpeg|3gp)$/.test(ext) ? 'video' : 'image'
      return <div key={path + cover.version} className={'photo card' + i}>
        <Thumb small file={{ name: leaf(path), path, ext, kind, mtime: 0, bytes: 0 }} />
      </div>
    })}
    <div className="folderLip" />
    {cover.badge && <b className={/^(Rust|JS|Go|Python|C\+\+|Java|\.NET)/.test(cover.badge) ? 'techTag' : 'docTag'}>{small ? cover.badge.split(' ')[0].slice(0, 3) : cover.badge}</b>}
  </div>
}
