import { useEffect, useState } from 'react'
import { ArrowUp, Plus, X } from 'lucide-react'
import { clean, parent, virtual } from './core'
import { FileTypeIcon } from './icons'

let sequence = 0
function tab(path = '') {
  return { id: ++sequence, trail: path ? [clean(path)] : [], cursor: 0, term: '', indexed: false, filter: '' }
}
type Tab = ReturnType<typeof tab>
type Panel = { id: number; tabs: Tab[]; current: number }
function panel(id: number, paths: string[], index = 0): Panel {
  const tabs = (paths.length ? paths : ['']).map(tab)
  return { id, tabs, current: (tabs[index] || tabs[0]).id }
}
const selected = (p: Panel) => p.tabs.find(t => t.id === p.current) || p.tabs[0]
const location = (t: Tab) => t.trail[t.cursor] || ''
const clamp = (ratio: number) => Math.min(.72, Math.max(.28, ratio))
const storage = 'visualWorkspace.v1'
function restore() {
  const empty = { panels: [panel(0, []), panel(1, [])], split: false, focus: 0, ratio: .5 }
  try {
    const saved = JSON.parse(localStorage.getItem(storage) || 'null')
    if (saved?.panels?.length !== 2) return empty
    const panels = saved.panels.map((p: { paths: string[]; index: number }, i: number) =>
      panel(i, p.paths.filter(v => typeof v === 'string' && /^[a-z]:\\/i.test(v)), p.index)) as Panel[]
    return { panels, split: !!saved.split, focus: saved.focus === 1 ? 1 : 0, ratio: clamp(Number(saved.ratio) || .5) }
  } catch { return empty }
}

export function useWorkspace(activate: () => void) {
  const [state, set] = useState(restore)
  const { panels, split, focus, ratio } = state
  useEffect(() => {
    const timer = setTimeout(() => {
      if (!location(selected(panels[focus]))) return
      const saved = JSON.stringify({
        split, ratio, focus: panels.findIndex(p => p.id === focus),
        panels: panels.map(p => ({ paths: p.tabs.map(location), index: p.tabs.indexOf(selected(p)) })),
      })
      if (localStorage.getItem(storage) !== saved) localStorage.setItem(storage, saved)
    }, 180)
    return () => clearTimeout(timer)
  }, [state])
  function boot(paths: string[], fallback: string) {
    set(s => ({ ...s, panels: s.panels.map(p => {
      if (!s.split && p.id !== s.focus) return p
      const more = p.id === s.focus ? paths.map(tab) : []
      const tabs = [...p.tabs.filter(t => location(t)), ...more]
      return tabs.length ? { ...p, tabs, current: more.at(-1)?.id ?? p.current } : panel(p.id, [fallback])
    }) }))
  }
  function select(id: number) {
    if (focus !== id) set(s => ({ ...s, focus: id }))
  }
  function controls(p: Panel) {
    const activeTab = selected(p)
    const path = location(activeTab)
    function change(fn: (panel: Panel) => Panel) {
      set(s => ({ ...s, panels: s.panels.map(item => item.id === p.id ? fn(item) : item) }))
    }
    function updateTab(id: number, fn: (tab: Tab) => Tab) {
      change(prev => ({ ...prev, tabs: prev.tabs.map(t => t.id === id ? fn(t) : t) }))
    }
    function setActiveTabId(current: number) {
      change(prev => ({ ...prev, current }))
    }
    function newTab(raw = path) {
      const t = tab(raw)
      change(prev => ({ ...prev, tabs: [...prev.tabs, t], current: t.id }))
      activate()
    }
    function closeTab(id: number) {
      change(prev => {
        if (prev.tabs.length <= 1) return prev
        const tabs = prev.tabs.filter(t => t.id !== id)
        const index = prev.tabs.findIndex(t => t.id === id)
        return { ...prev, tabs, current: prev.current === id ? (tabs[index] || tabs[tabs.length - 1]).id : prev.current }
      })
    }
    const reset = () => updateTab(activeTab.id, t => ({ ...t, term: '', indexed: false, filter: '' }))
    function go(raw: string) {
      const next = clean(raw)
      if (!next) return
      activate()
      updateTab(activeTab.id, t => {
        const trail = next === location(t) ? t.trail : [...t.trail.slice(0, t.cursor + 1), next]
        return { ...t, trail, cursor: trail === t.trail ? t.cursor : trail.length - 1, term: '', indexed: false, filter: '' }
      })
    }
    function jump(cursor: number) {
      if (!activeTab.trail[cursor]) return
      activate()
      updateTab(activeTab.id, t => ({ ...t, cursor, term: '', indexed: false, filter: '' }))
    }
    return { ...p, activeTab, path, updateTab, setActiveTabId, newTab, closeTab, go, jump, reset }
  }
  const views = panels.map(controls)
  return {
    views, active: views.find(p => p.id === focus)!, split, ratio, boot, select,
    resize: (ratio: number) => set(s => ({ ...s, ratio: clamp(ratio) })),
    swap: () => set(s => ({ ...s, panels: [...s.panels].reverse() })),
    toggle: () => set(s => ({ ...s, split: !s.split, panels: s.panels.map(p =>
      !s.split && !location(selected(p)) ? panel(p.id, [views.find(v => v.id === focus)!.path]) : p) })),
  }
}

type View = ReturnType<typeof useWorkspace>['active']
export function PanelTabs({ view, name, split }: { view: View; name: (path: string) => string; split: boolean }) {
  useEffect(() => {
    document.querySelector('[data-panel="' + view.id + '"] .tabItem.active')?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  }, [view.current, view.id])
  return <div className="tabBar row" role="tablist">
    {split && <button className="icon" title="向上一级" onClick={() => view.go(parent(view.path))}><ArrowUp /></button>}
    {view.tabs.map(t => {
      const path = location(t)
      const title = t.indexed ? '索引搜索' : path ? name(path) : '新标签页'
      return <div key={t.id} role="tab" aria-selected={t.id === view.current} title={path || title}
        className={'tabItem row ' + (t.id === view.current ? 'active' : '')}
        onClick={() => view.setActiveTabId(t.id)}
        onMouseDown={e => { if (e.button === 1) { e.preventDefault(); view.closeTab(t.id) } }}>
        <FileTypeIcon file={{ kind: virtual(path) ? 'archive' : 'folder', ext: virtual(path) ? 'zip' : '' }} size={15} />
        <span className="ellipsis">{title}</span>
        {view.tabs.length > 1 && <button className="tabClose" title="关闭标签页 Ctrl+W"
          onClick={e => { e.stopPropagation(); view.closeTab(t.id) }}><X size={12} /></button>}
      </div>
    })}
    <button className="tabAdd" title="新建标签页 Ctrl+T" onClick={() => view.newTab()}><Plus size={15} /></button>
  </div>
}

export function Divider({ resize, ratio }: Pick<ReturnType<typeof useWorkspace>, 'resize' | 'ratio'>) {
  return <div className="divider" role="separator" aria-orientation="vertical" tabIndex={0}
    aria-valuenow={Math.round(100 * ratio)} title="拖动调整分栏，双击等分"
    onDoubleClick={() => resize(.5)}
    onKeyDown={e => {
      if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
        e.stopPropagation()
        resize(ratio + (e.key === 'ArrowLeft' ? -.03 : .03))
      }
    }}
    onPointerDown={e => e.currentTarget.setPointerCapture(e.pointerId)}
    onPointerMove={e => {
      if (!e.currentTarget.hasPointerCapture(e.pointerId)) return
      const rect = e.currentTarget.parentElement!.getBoundingClientRect()
      resize((e.clientX - rect.left) / rect.width)
    }} />
}
