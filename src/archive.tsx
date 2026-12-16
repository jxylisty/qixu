import { useEffect, useState } from 'react'
import { ArchiveRestore, FolderTree } from 'lucide-react'
import { api, Dialog, Menu, type Item, type Notify } from './core'

type Selection = () => Promise<Item[] | null>
export function ArchiveTools({ path, go, count, resolve, notify }: {
  path: string; go: (p: string) => void; count: number; resolve: Selection; notify: Notify
}) {
  const [target, choose] = useState<{ path: string; selected: string[]; dest: string; title: string }>()
  const [tree, showTree] = useState(false)
  const root = path.slice(0, path.indexOf('!/') + 2)
  async function pick(scope: 'selected' | 'current' | 'all') {
    const items = scope === 'selected' ? await resolve() : []
    if (!items || (scope === 'selected' && !items.length)) return
    const dest = await api<string | null>('pick').catch(e => notify(String(e)))
    if (dest) choose({
      path: scope === 'all' ? root : path, selected: items.map(it => it.path), dest,
      title: scope === 'all' ? '提取整个 ZIP' : scope === 'current' ? '提取当前目录内容' : '提取所选 ' + items.length + ' 项',
    })
  }
  function start(conflict: 'skip' | 'rename') {
    choose(undefined)
    api('extract_zip', { req: { ...target, conflict } }).catch(e => notify(String(e)))
  }
  return <>
    <button className="icon" title="包内目录树" onClick={() => showTree(true)}><FolderTree /></button>
    <Menu label={<><ArchiveRestore />提取</>} title="提取 ZIP">
      <button disabled={!count} onClick={() => pick('selected')}>提取所选 ({count})</button>
      <button onClick={() => pick('current')}>提取当前目录</button>
      <button onClick={() => pick('all')}>提取整个 ZIP</button>
    </Menu>
    {tree && <ArchiveTree root={root} close={() => showTree(false)} go={go} />}
    {target && <Dialog title={target.title} close={() => choose(undefined)}>
      <p className="select">目标目录　{target.dest}</p>
      <p>同名文件和文件夹按顶层项目处理，不合并目录。取消时保留已完成的项目。</p>
      <div className="row end">
        <button className="outline" onClick={() => choose(undefined)}>取消</button>
        <button className="outline" onClick={() => start('skip')}>跳过冲突</button>
        <button className="primary" onClick={() => start('rename')}>自动改名并提取</button>
      </div>
    </Dialog>}
  </>
}

function ArchiveTree({ root, go, close }: { root: string; go: (path: string) => void; close: () => void }) {
  const [folders, set] = useState<string[]>()
  const [error, fail] = useState('')
  const [page, turn] = useState(0)
  useEffect(() => {
    api<string[]>('archive_folders', { path: root }).then(set).catch(e => fail(String(e)))
  }, [root])
  return <Dialog title="包内目录树" close={close}>
    {error || (!folders ? '正在读取…' : <div className="zipTree">
      {folders.slice(page * 150, page * 150 + 150).map(name =>
        <button key={name} className="flat" title={name || root}
          style={{ paddingLeft: 8 + Math.min(12, name ? name.split('/').length : 0) * 15 }}
          onClick={() => { close(); go(root + name) }}>
          <FolderTree /><span className="ellipsis">{name.split('/').pop() || 'ZIP 根目录'}</span>
        </button>)}
    </div>)}
    {folders && folders.length > 150 && <div className="row end">
      <button className="outline" disabled={!page} onClick={() => turn(page - 1)}>上一页</button>
      <button className="outline" disabled={(page + 1) * 150 >= folders.length} onClick={() => turn(page + 1)}>下一页</button>
    </div>}
  </Dialog>
}
