import { useEffect, useMemo, useState } from 'react'
import {
  FolderGit2,
  Boxes,
  GitBranch,
  Clock3,
  Archive,
  FolderSearch,
  ShieldCheck,
  FolderOpen,
  ExternalLink,
  AlertTriangle,
  Layers,
  Search,
  ChevronRight,
  GitFork,
} from 'lucide-react'
import {
  api,
  count,
  date,
  Dialog,
  format,
  launch,
  type ArchaeologyOverview,
  type Notify,
  type ProjectDetailData,
  type ProjectSummary,
} from './core'
import { FileTypeIcon, StatusIcon } from './icons'

type Props = {
  root: string
  version: number
  go: (path: string) => void
  notify: Notify
}

type ArchTab = 'ranking' | 'artifacts' | 'backups' | 'stale' | 'unassigned'

const typeColors: Record<string, string> = {
  Rust: '#c85a32',
  'Node.js': '#2e8b57',
  Python: '#2c6eb5',
  Go: '#0884a3',
  Java: '#b8621c',
  'C/C++': '#5b56c2',
  '.NET': '#7a48b8',
}

const catMeta: Record<string, [string, string]> = {
  dependency: ['依赖', '#2c6eb5'],
  build_artifact: ['构建产物', '#c85a32'],
  cache: ['缓存', '#9a6b14'],
  test_artifact: ['测试产物', '#7a48b8'],
  git_history: ['Git 历史', '#4e6268'],
  documentation: ['文档', '#147e69'],
  backup: ['备份', '#0884a3'],
  unconfirmed: ['待确认', '#b84b44'],
}

const regenLabel: Record<string, [string, string]> = {
  high: ['可重新生成', 'regen-high'],
  medium: ['谨慎确认', 'regen-med'],
  uncertain: ['待确认', 'regen-warn'],
  none: ['不可自动重建', 'regen-none'],
}

const confLabel: Record<string, [string, string]> = {
  high: ['高置信', 'conf-high'],
  medium: ['中置信', 'conf-med'],
  low: ['低置信/待确认', 'conf-low'],
}

const gitKindLabel: Record<string, string> = {
  repo: '独立 Git 仓库',
  submodule: 'Git 子模块',
  worktree: 'Git Worktree',
  gitfile: 'Git 链接目录',
  inherited: '继承自上级仓库',
  none: '未检测到 Git',
}

function ProportionBar({ p }: { p: ProjectSummary }) {
  const sum =
    p.source_bytes +
    p.dep_bytes +
    p.build_bytes +
    p.cache_bytes +
    p.test_bytes +
    p.git_bytes +
    p.doc_bytes +
    p.other_artifact_bytes
  if (!sum) return <div className="archBar empty" />
  const segs: [string, number, string][] = [
    ['源码', p.source_bytes, '#147e69'],
    ['依赖', p.dep_bytes, '#2c6eb5'],
    ['构建', p.build_bytes, '#c85a32'],
    ['缓存', p.cache_bytes, '#9a6b14'],
    ['测试', p.test_bytes, '#7a48b8'],
    ['Git', p.git_bytes, '#4e6268'],
    ['文档', p.doc_bytes, '#0884a3'],
    ['待确认', p.other_artifact_bytes, '#b84b44'],
  ]
  return (
    <div className="archBar" title={`源码 ${format(p.source_bytes)} · 依赖 ${format(p.dep_bytes)} · 构建 ${format(p.build_bytes)}`}>
      {segs
        .filter(([, b]) => b > 0)
        .map(([label, b, color]) => (
          <span
            key={label}
            className="archSeg"
            style={{ width: Math.max(2, (b / sum) * 100) + '%', background: color }}
            title={`${label}: ${format(b)}`}
          />
        ))}
    </div>
  )
}

export default function ProjectArchaeology({ root, version, go, notify }: Props) {
  const [staleDays, setStaleDays] = useState(180)
  const [data, setData] = useState<ArchaeologyOverview>()
  const [error, setError] = useState('')
  const [tab, setTab] = useState<ArchTab>('ranking')
  const [search, setSearch] = useState('')
  const [typeFilter, setTypeFilter] = useState('')
  const [sortBy, setSortBy] = useState<'inclusive' | 'own' | 'artifacts' | 'stale'>('inclusive')
  const [selectedId, setSelectedId] = useState('')
  const [detail, setDetail] = useState<ProjectDetailData | null>(null)
  const [detailLoading, setDetailLoading] = useState(false)

  useEffect(() => {
    let valid = true
    setError('')
    api<ArchaeologyOverview>('projects_overview', { root, staleDays })
      .then((res) => {
        if (valid) setData(res)
      })
      .catch((e) => {
        if (valid) setError(String(e))
      })
    return () => {
      valid = false
    }
  }, [root, version, staleDays])

  useEffect(() => {
    if (!selectedId) {
      setDetail(null)
      return
    }
    let valid = true
    setDetailLoading(true)
    api<ProjectDetailData>('project_detail', { projectId: selectedId })
      .then((res) => {
        if (valid) setDetail(res)
      })
      .catch((e) => {
        if (valid) {
          notify(String(e))
          setSelectedId('')
        }
      })
      .finally(() => {
        if (valid) setDetailLoading(false)
      })
    return () => {
      valid = false
    }
  }, [selectedId])

  const filteredProjects = useMemo(() => {
    if (!data) return []
    const q = search.trim().toLowerCase()
    const list = data.projects.filter((p) => {
      if (typeFilter && p.primary_type !== typeFilter && !p.tech_types.includes(typeFilter)) {
        return false
      }
      if (q) {
        const hay = `${p.name} ${p.path} ${p.primary_type} ${p.evidence.join(' ')}`.toLowerCase()
        if (!hay.includes(q)) return false
      }
      return true
    })
    list.sort((a, b) => {
      if (sortBy === 'own') return b.total_bytes - a.total_bytes
      if (sortBy === 'artifacts') {
        const aa = a.dep_bytes + a.build_bytes + a.cache_bytes + a.test_bytes
        const bb = b.dep_bytes + b.build_bytes + b.cache_bytes + b.test_bytes
        return bb - aa
      }
      if (sortBy === 'stale') return (a.source_mtime || 0) - (b.source_mtime || 0)
      return b.inclusive_bytes - a.inclusive_bytes
    })
    return list
  }, [data, search, typeFilter, sortBy])

  const staleProjects = useMemo(() => {
    if (!data) return []
    return data.projects
      .filter((p) => p.source_mtime > 0 && p.stale_days_ago >= staleDays)
      .sort((a, b) => a.source_mtime - b.source_mtime)
  }, [data, staleDays])

  if (error) {
    return (
      <div className="errorBanner row">
        <StatusIcon kind="error" size={16} />
        <span>{error}</span>
      </div>
    )
  }

  if (!data) {
    return (
      <div className="resultLoading row">
        <StatusIcon kind="loading" size={20} />
        <span>正在构建项目考古视图…</span>
      </div>
    )
  }

  const st = data.storage
  const totalDistBytes = st.total_project_bytes || 1

  return (
    <div className="archWrap">
      <div className="callout row archNotice">
        <ShieldCheck size={18} />
        <div>
          <b>项目考古 · 完全只读关系引擎</b>
          <p>
            依据清单文件、Git 仓库与目录结构建立确定性关系；大型依赖与构建目录采用轻量统计，不会自动删除或移动任何文件。
          </p>
        </div>
      </div>

      <div className="archKpis">
        <div className="archKpi">
          <span className="row">
            <FolderGit2 size={15} /> 项目数量
          </span>
          <strong>{count(data.counts.projects)}</strong>
          <small>
            Monorepo {data.counts.monorepos} · 混合 {data.counts.mixed} · 子模块 {data.counts.submodules}
          </small>
        </div>
        <div className="archKpi">
          <span className="row">
            <Layers size={15} /> 项目总占用（去重）
          </span>
          <strong>{format(st.total_project_bytes)}</strong>
          <small>
            源码 {format(st.source_bytes)} · Git {format(st.git_bytes)} · 文档 {format(st.doc_bytes)}
          </small>
        </div>
        <div className="archKpi">
          <span className="row">
            <Boxes size={15} /> 依赖与构建产物
          </span>
          <strong>{format(st.artifact_total_bytes)}</strong>
          <small>
            依赖 {format(st.dep_bytes)} · 构建 {format(st.build_bytes)} · 缓存 {format(st.cache_bytes)}
          </small>
        </div>
        <div className="archKpi">
          <span className="row">
            <Clock3 size={15} /> 休眠与待确认
          </span>
          <strong>
            {count(data.counts.stale)} <small>/ {count(data.counts.unassigned)} 待确认</small>
          </strong>
          <small>
            关联备份 {data.counts.backups} · 已迁移 {data.counts.migrated} · 仅.git {data.counts.unclassified_git}
          </small>
        </div>
      </div>

      <div className="archGrid">
        <div className="archPanel">
          <div className="row">
            <h3>项目类型分布</h3>
            <span className="space" />
            {typeFilter && (
              <button className="flat" onClick={() => setTypeFilter('')}>
                清除筛选 ({typeFilter})
              </button>
            )}
          </div>
          {!data.type_distribution.length ? (
            <p className="archEmpty">当前索引范围尚未发现明确类型的开发项目。</p>
          ) : (
            <div className="archTypes">
              {data.type_distribution.map((t) => {
                const active = typeFilter === t.primary_type
                return (
                  <button
                    key={t.primary_type}
                    className={'archTypePill ' + (active ? 'active' : '')}
                    onClick={() => {
                      setTypeFilter(active ? '' : t.primary_type)
                      setTab('ranking')
                    }}
                  >
                    <i style={{ background: typeColors[t.primary_type] || '#607073' }} />
                    <span>{t.primary_type}</span>
                    <small>{count(t.count)}</small>
                    <b>{format(t.bytes)}</b>
                  </button>
                )
              })}
            </div>
          )}
        </div>

        <div className="archPanel">
          <h3>空间构成（无嵌套重复计算）</h3>
          <div className="archBar large">
            {(
              [
                ['源码', st.source_bytes, '#147e69'],
                ['依赖', st.dep_bytes, '#2c6eb5'],
                ['构建产物', st.build_bytes, '#c85a32'],
                ['缓存', st.cache_bytes, '#9a6b14'],
                ['测试产物', st.test_bytes, '#7a48b8'],
                ['Git 历史', st.git_bytes, '#4e6268'],
                ['文档', st.doc_bytes, '#0884a3'],
                ['待确认', st.other_bytes, '#b84b44'],
              ] as const
            )
              .filter(([, b]) => b > 0)
              .map(([label, b, color]) => (
                <span
                  key={label}
                  className="archSeg"
                  style={{ width: Math.max(2, (b / totalDistBytes) * 100) + '%', background: color }}
                  title={`${label}: ${format(b)}`}
                />
              ))}
          </div>
          <div className="archLegend">
            {(
              [
                ['源码', st.source_bytes, '#147e69'],
                ['依赖', st.dep_bytes, '#2c6eb5'],
                ['构建产物', st.build_bytes, '#c85a32'],
                ['缓存/测试', st.cache_bytes + st.test_bytes, '#9a6b14'],
                ['Git 历史', st.git_bytes, '#4e6268'],
                ['文档', st.doc_bytes, '#0884a3'],
                ['待确认', st.other_bytes, '#b84b44'],
              ] as const
            ).map(([label, b, color]) => (
              <span key={label} className="row">
                <i style={{ background: color }} />
                <span>{label}</span>
                <b>{format(b)}</b>
              </span>
            ))}
          </div>
        </div>
      </div>

      <div className="archSubTabs row">
        <div className="tabs">
          {(
            [
              ['ranking', `空间占用排名 (${data.projects.length})`],
              ['artifacts', `依赖与构建产物 (${data.artifacts.length})`],
              ['backups', `项目关联备份 (${data.backups.length})`],
              ['stale', `长期未变化 (${staleProjects.length})`],
              ['unassigned', `未识别归属 (${data.unassigned.length})`],
            ] as [ArchTab, string][]
          ).map(([k, label]) => (
            <button key={k} className={tab === k ? 'chosen' : ''} onClick={() => setTab(k)}>
              {label}
            </button>
          ))}
        </div>
      </div>

      {tab === 'ranking' && (
        <div className="archListWrap">
          <div className="archFilterBar row">
            <div className="archSearch row">
              <Search size={14} />
              <input
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder="筛选项目名称、路径或清单证据…"
              />
            </div>
            <span className="space" />
            <select aria-label="项目排序" value={sortBy} onChange={(e) => setSortBy(e.target.value as typeof sortBy)}>
              <option value="inclusive">按总占用（含子项目）</option>
              <option value="own">按自身占用（不含嵌套子项目）</option>
              <option value="artifacts">按依赖与产物占用</option>
              <option value="stale">按最久未修改源码</option>
            </select>
          </div>
          {!filteredProjects.length ? (
            <p className="archEmpty">没有匹配筛选条件的项目。</p>
          ) : (
            <div className="archScroll">
              {filteredProjects.map((p) => (
                <div className="archRow row" key={p.id} onClick={() => setSelectedId(p.id)}>
                  <span className="archTypeDot" style={{ background: typeColors[p.primary_type] || '#607073' }} />
                  <div className="space archMain">
                    <div className="row archTitleLine">
                      <b>{p.name}</b>
                      <span className="tag">{p.tech_types.join(' + ')}</span>
                      {p.is_monorepo && <span className="tag">Monorepo</span>}
                      {p.is_mixed && <span className="tag">混合项目</span>}
                      {p.git_kind === 'submodule' && <span className="tag">子模块</span>}
                      {!!p.previous_paths.length && <span className="tag">已迁移</span>}
                      {p.sibling_paths_count > 1 && <span className="tag">{p.sibling_paths_count} 处路径</span>}
                      {p.scan_status === 'unreadable' && <span className="tag guess">部分目录权限受限（保留旧索引）</span>}
                    </div>
                    <small className="ellipsis select" title={p.path}>
                      {p.parent_name ? `上级: ${p.parent_name} · ` : ''}
                      {p.path}
                    </small>
                    <ProportionBar p={p} />
                  </div>
                  <div className="archMetaCol">
                    <b>{format(p.inclusive_bytes)}</b>
                    {p.child_count > 0 && <small>自身 {format(p.total_bytes)} · {p.child_count} 子项目</small>}
                    <small>源码更新 {date(p.source_mtime, true)}</small>
                  </div>
                  <button
                    className="icon"
                    title="在栖序中打开目录"
                    onClick={(e) => {
                      e.stopPropagation()
                      go(p.path)
                    }}
                  >
                    <ExternalLink size={15} />
                  </button>
                  <button
                    className="icon"
                    title="在资源管理器中定位"
                    onClick={(e) => {
                      e.stopPropagation()
                      launch(p.path, true, notify)
                    }}
                  >
                    <FolderOpen size={15} />
                  </button>
                  <ChevronRight size={15} className="archChevron" />
                </div>
              ))}
            </div>
          )}
        </div>
      )}

      {tab === 'artifacts' && (
        <div className="archScroll">
          {!data.artifacts.length ? (
            <p className="archEmpty">未检测到依赖、构建产物或缓存目录。</p>
          ) : (
            data.artifacts.map((a) => {
              const [catText, catColor] = catMeta[a.category] || ['其他', '#607073']
              const [regenText, regenCls] = regenLabel[a.regenerability] || ['待确认', 'regen-warn']
              return (
                <div className="archRow row" key={a.id}>
                  <span className="archTypeDot" style={{ background: catColor }} />
                  <div className="space archMain">
                    <div className="row archTitleLine">
                      <b>{a.name}</b>
                      <span className="tag">{catText}</span>
                      <span className={'tag ' + regenCls}>{regenText}</span>
                      {a.needs_review && <span className="tag guess">需人工确认</span>}
                      {a.project_name && (
                        <button
                          className="plain link"
                          onClick={() => a.project_id && setSelectedId(a.project_id)}
                        >
                          所属: {a.project_name}
                        </button>
                      )}
                    </div>
                    <small className="ellipsis select" title={a.path}>
                      {a.path}
                    </small>
                    <small className="archEvidence">{a.evidence}</small>
                  </div>
                  <div className="archMetaCol">
                    <b>{format(a.bytes)}</b>
                    <small>{count(a.file_count)} 个文件</small>
                  </div>
                  <button className="icon" title="在资源管理器中定位" onClick={() => launch(a.path, true, notify)}>
                    <FolderOpen size={15} />
                  </button>
                </div>
              )
            })
          )}
        </div>
      )}

      {tab === 'backups' && (
        <div className="archScroll">
          {!data.backups.length ? (
            <p className="archEmpty">未发现匹配的项目备份归档、备份目录或跨路径克隆。</p>
          ) : (
            data.backups.map((b, i) => {
              const [cText, cCls] = confLabel[b.confidence] || ['待确认', 'conf-low']
              const kindText =
                b.kind === 'same_project_clone'
                  ? '同一项目多路径副本'
                  : b.kind === 'archive_backup'
                    ? '归档备份文件'
                    : '疑似备份目录'
              return (
                <div className="archRow row" key={b.path + i}>
                  <Archive size={18} className="archIconMuted" />
                  <div className="space archMain">
                    <div className="row archTitleLine">
                      <b>{b.name}</b>
                      <span className="tag">{kindText}</span>
                      <span className={'tag ' + cCls}>{cText}</span>
                      {b.needs_review && <span className="tag guess">待确认</span>}
                      <button className="plain link" onClick={() => setSelectedId(b.project_id)}>
                        关联项目: {b.project_name}
                      </button>
                    </div>
                    <small className="ellipsis select" title={b.path}>
                      {b.path}
                    </small>
                    <small className="archEvidence">{b.evidence}</small>
                  </div>
                  <div className="archMetaCol">
                    <b>{format(b.bytes)}</b>
                    <small>{date(b.mtime, true)}</small>
                  </div>
                  <button className="icon" title="在资源管理器中定位" onClick={() => launch(b.path, true, notify)}>
                    <FolderOpen size={15} />
                  </button>
                </div>
              )
            })
          )}
        </div>
      )}

      {tab === 'stale' && (
        <div className="archListWrap">
          <div className="archFilterBar row">
            <small>按源码与清单文件最新修改时间判断（不统计 node_modules / target / .git 变动）</small>
            <span className="space" />
            <select aria-label="休眠阈值" value={staleDays} onChange={(e) => setStaleDays(Number(e.target.value))}>
              <option value={90}>超过 90 天未变化</option>
              <option value={180}>超过 180 天未变化</option>
              <option value={365}>超过 365 天未变化</option>
            </select>
          </div>
          {!staleProjects.length ? (
            <p className="archEmpty">当前阈值下没有长期未变化的项目。</p>
          ) : (
            <div className="archScroll">
              {staleProjects.map((p) => (
                <div className="archRow row" key={p.id} onClick={() => setSelectedId(p.id)}>
                  <Clock3 size={18} className="archIconMuted" />
                  <div className="space archMain">
                    <div className="row archTitleLine">
                      <b>{p.name}</b>
                      <span className="tag">{p.primary_type}</span>
                      <span className="tag guess">{p.stale_days_ago} 天未更新源码</span>
                    </div>
                    <small className="ellipsis select">{p.path}</small>
                  </div>
                  <div className="archMetaCol">
                    <b>{format(p.inclusive_bytes)}</b>
                    <small>依赖/产物 {format(p.dep_bytes + p.build_bytes)}</small>
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>
      )}

      {tab === 'unassigned' && (
        <div className="archScroll">
          {!data.unassigned.length ? (
            <p className="archEmpty">未发现孤立的 .git 目录、无归属依赖目录或大型未分类目录。</p>
          ) : (
            data.unassigned.map((u) => (
              <div className="archRow row" key={u.path}>
                {u.kind === 'standalone_git' ? (
                  <GitFork size={18} className="archIconMuted" />
                ) : u.kind === 'orphan_artifact' ? (
                  <AlertTriangle size={18} className="archIconMuted" />
                ) : (
                  <FolderSearch size={18} className="archIconMuted" />
                )}
                <div className="space archMain">
                  <div className="row archTitleLine">
                    <b>{u.name}</b>
                    <span className="tag guess">
                      {u.kind === 'standalone_git'
                        ? '仅 .git · 类型待确认'
                        : u.kind === 'orphan_artifact'
                          ? '孤立产物 · 归属待确认'
                          : '未识别项目目录'}
                    </span>
                  </div>
                  <small className="ellipsis select" title={u.path}>
                    {u.path}
                  </small>
                  <small className="archEvidence">{u.reason}</small>
                </div>
                <div className="archMetaCol">
                  <b>{format(u.bytes)}</b>
                  <small>{date(u.mtime, true)}</small>
                </div>
                <button className="icon" title="在栖序中打开" onClick={() => go(u.path)}>
                  <ExternalLink size={15} />
                </button>
                <button className="icon" title="在资源管理器中定位" onClick={() => launch(u.path, true, notify)}>
                  <FolderOpen size={15} />
                </button>
              </div>
            ))
          )}
        </div>
      )}

      {selectedId && (
        <Dialog
          title={detail ? `项目详情 · ${detail.project.name}` : '正在加载项目详情…'}
          close={() => setSelectedId('')}
        >
          {detailLoading || !detail ? (
            <div className="resultLoading row">
              <StatusIcon kind="loading" size={20} />
              <span>读取数字资产关系…</span>
            </div>
          ) : (
            <div className="archDetail">
              <div className="archDetailHead row">
                <FileTypeIcon file={{ kind: 'folder', ext: '' }} size={28} />
                <div className="space">
                  <div className="row archTitleLine">
                    <b>{detail.project.name}</b>
                    <span className="tag">{detail.project.tech_types.join(' + ')}</span>
                    <span className={'tag ' + confLabel[detail.project.confidence][1]}>
                      {confLabel[detail.project.confidence][0]}
                    </span>
                    {detail.project.is_monorepo && <span className="tag">Monorepo</span>}
                  </div>
                  <small className="select">{detail.project.path}</small>
                </div>
                <button className="outline" onClick={() => go(detail.project.path)}>
                  浏览目录
                </button>
                <button className="outline" onClick={() => launch(detail.project.path, true, notify)}>
                  定位
                </button>
              </div>

              <div className="archDetailSection">
                <h4>身份与识别证据</h4>
                <div className="archKv">
                  <span>身份标识</span>
                  <code className="select">{detail.project.identity_key}</code>
                  <span>识别证据</span>
                  <span>{detail.project.evidence.join('、') || '—'}</span>
                  <span>Git 关联</span>
                  <span className="row">
                    <GitBranch size={14} />
                    {gitKindLabel[detail.project.git_kind] || detail.project.git_kind}
                    {detail.project.git_branch ? ` · 分支 ${detail.project.git_branch}` : ''}
                    {detail.project.git_remote ? ` · ${detail.project.git_remote}` : ''}
                  </span>
                  <span>源码活跃度</span>
                  <span>
                    {date(detail.project.source_mtime)} · {detail.project.source_files} 个源码文件 ({format(detail.project.source_bytes)})
                  </span>
                </div>
                {!!detail.project.previous_paths.length && (
                  <p className="archEvidence">
                    检测到历史迁移路径：{detail.project.previous_paths.join(' → ')}
                  </p>
                )}
              </div>

              {(detail.parent || detail.children.length > 0 || detail.siblings.length > 0) && (
                <div className="archDetailSection">
                  <h4>层级与跨路径关系</h4>
                  {detail.parent && (
                    <div className="archRelRow row">
                      <span className="tag">上级项目</span>
                      <button className="plain link" onClick={() => setSelectedId(detail.parent!.id)}>
                        {detail.parent.name} ({detail.parent.path})
                      </button>
                    </div>
                  )}
                  {detail.children.map((c) => (
                    <div className="archRelRow row" key={c.id}>
                      <span className="tag">子项目</span>
                      <button className="plain link" onClick={() => setSelectedId(c.id)}>
                        {c.name} · {c.primary_type} ({format(c.inclusive_bytes)})
                      </button>
                    </div>
                  ))}
                  {detail.siblings.map((s) => (
                    <div className="archRelRow row" key={s.id}>
                      <span className="tag">同源路径</span>
                      <button className="plain link" onClick={() => setSelectedId(s.id)}>
                        {s.path} ({format(s.inclusive_bytes)})
                      </button>
                    </div>
                  ))}
                </div>
              )}

              <div className="archDetailSection">
                <h4>关联数字资产 ({detail.artifacts.length})</h4>
                {!detail.artifacts.length ? (
                  <p className="archEmpty">未检测到独立的依赖、构建产物、文档或备份记录。</p>
                ) : (
                  <div className="archDetailArtifacts">
                    {detail.artifacts.map((a) => {
                      const [catText] = catMeta[a.category] || ['其他', '#607073']
                      const [regenText, regenCls] = regenLabel[a.regenerability] || ['待确认', 'regen-warn']
                      return (
                        <div className="archArtRow row" key={a.id}>
                          <div className="space">
                            <div className="row archTitleLine">
                              <b>{a.name}</b>
                              <span className="tag">{catText}</span>
                              <span className={'tag ' + regenCls}>{regenText}</span>
                              {a.needs_review && <span className="tag guess">待确认</span>}
                            </div>
                            <small className="ellipsis select">{a.path}</small>
                            <small className="archEvidence">{a.evidence}</small>
                          </div>
                          <div className="archMetaCol">
                            <b>{format(a.bytes)}</b>
                            <small>{count(a.file_count)} 文件</small>
                          </div>
                          <button className="icon" title="定位" onClick={() => launch(a.path, true, notify)}>
                            <FolderOpen size={14} />
                          </button>
                        </div>
                      )
                    })}
                  </div>
                )}
              </div>
            </div>
          )}
        </Dialog>
      )}
    </div>
  )
}
