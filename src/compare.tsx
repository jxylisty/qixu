import { useEffect, useState } from 'react'
import { Dialog, api, format, date, kinds } from './core'

type Props = { left: string; right: string; close: () => void }
type Entry = { name: string; kind: string; bytes: number; mtime: number }
type Row = { name: string; left?: Entry; right?: Entry; status: string }
type Result = {
  left_count: number
  right_count: number
  left_bytes: number
  right_bytes: number
  total: number
  items: Row[]
}

export default function Compare({ left, right, close }: Props) {
  const [data, setData] = useState<Result>()
  const [offset, setOffset] = useState(0)
  const [error, setError] = useState('')
  const [loading, setLoading] = useState(false)
  const [checking, setChecking] = useState<string[]>([])
  const [hashes, setHashes] = useState<Record<string, boolean | null>>({})

  useEffect(() => {
    let dead = false
    setLoading(true)
    setError('')
    api<Result>('compare_dirs', { left, right, offset })
      .then((result) => { if (!dead) setData(result) })
      .catch((e) => { if (!dead) setError(String(e)) })
      .finally(() => { if (!dead) setLoading(false) })
    return () => { dead = true }
  }, [left, right, offset])

  async function check(row: Row) {
    if (!row.left || !row.right || row.left.kind === 'folder' || checking.includes(row.name)) return
    setChecking((current) => [...current, row.name])
    try {
      const result = await api<{ name: string; equal: boolean | null }[]>(
        'compare_content', { left, right, names: [row.name] },
      )
      setHashes((current) => ({ ...current, [row.name]: result[0]?.equal ?? null }))
    } catch (e) { setError(String(e)) }
    finally { setChecking((current) => current.filter((name) => name !== row.name)) }
  }

  function details(entry?: Entry) {
    return entry ? `${kinds[entry.kind]?.[0] || entry.kind} · ${format(entry.bytes)} · ${date(entry.mtime)}` : '—'
  }

  return (
    <Dialog title="目录比较" close={close}>
      <div className="compare">
        <div className="compare-head">
          <div title={left}>左侧　{left}</div>
          <div title={right}>右侧　{right}</div>
        </div>
        {error && <p className="compare-error">{error}</p>}
        {loading && <p className="compare-loading">正在读取目录…</p>}
        {data && <>
          <p className="compare-summary">
            左侧 {data.left_count} 项 · {format(data.left_bytes)}　　右侧 {data.right_count} 项 · {format(data.right_bytes)}
          </p>
          <div className="compare-list">
            <div className="compare-columns"><span>名称</span><span>左侧信息</span><span>右侧信息</span><span>比较</span></div>
            {data.items.map((row) => (
              <div className="compare-row" key={row.name}>
                <b title={row.name}>{row.name}</b>
                <span title={details(row.left)}>{details(row.left)}</span>
                <span title={details(row.right)}>{details(row.right)}</span>
                <span className="compare-result">
                  {row.left && row.right && row.left.kind !== 'folder' && row.right.kind !== 'folder' ? <>
                    <button className="outline" disabled={checking.includes(row.name)} onClick={() => check(row)}>
                      {checking.includes(row.name) ? '比较中…' : '比对内容'}
                    </button>
                    {hashes[row.name] === true ? '一致' : hashes[row.name] === false ? '不同' : hashes[row.name] === null ? '无法读取' : row.status}
                  </> : row.status}
                  {row.left && row.right && (row.left.bytes !== row.right.bytes || row.left.mtime !== row.right.mtime) &&
                    <small>大小 {row.left.bytes === row.right.bytes ? '相同' : '不同'} · 时间 {row.left.mtime === row.right.mtime ? '相同' : '不同'}</small>}
                </span>
              </div>
            ))}
          </div>
          <div className="compare-pages">
            <button className="outline" disabled={!offset || loading} onClick={() => setOffset(Math.max(0, offset - 200))}>上一页</button>
            <span>{data.total ? `${offset + 1}–${Math.min(offset + 200, data.total)} / ${data.total}` : '0 / 0'}</span>
            <button className="outline" disabled={offset + 200 >= data.total || loading} onClick={() => setOffset(offset + 200)}>下一页</button>
          </div>
        </>}
      </div>
      <style>{`
        .dialog:has(.compare) { width: min(1100px, calc(100vw - 40px)); }
        .compare { width: 100%; min-width: 0; }
        .compare-head { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; margin: 8px 0; }
        .compare-head div { overflow-wrap: anywhere; min-width: 0; color: var(--muted); }
        .compare-summary { margin: 10px 0; }
        .compare-list { max-height: 54vh; overflow: auto; }
        .compare-columns, .compare-row { display: grid; grid-template-columns: minmax(130px,1.3fr) minmax(120px,1fr) minmax(120px,1fr) minmax(150px,1fr); gap: 10px; align-items: center; padding: 8px; border-bottom: 1px solid var(--line,#8883); }
        .compare-columns { position: sticky; top: 0; background: var(--panel); font-weight: 600; }
        .compare-row b, .compare-row span { min-width: 0; overflow-wrap: anywhere; }
        .compare-result { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
        .compare-result small { width: 100%; color: var(--muted); }
        .compare-error { color: var(--danger,#d44); overflow-wrap: anywhere; }
        .compare-loading { color: var(--muted); }
        .compare-pages { display: flex; justify-content: center; align-items: center; gap: 16px; padding: 12px; }
        @media (max-width: 700px) { .compare-columns,.compare-row { grid-template-columns: minmax(100px,1fr) minmax(90px,1fr) minmax(90px,1fr); } .compare-columns span:last-child {display:none} .compare-result { grid-column:1/-1; } }
      `}</style>
    </Dialog>
  )
}
