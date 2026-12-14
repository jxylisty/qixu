import { type Summary, kinds, format, count } from './core'

export type Advice = { section: string; title: string; fact: string; action: string; inferred: boolean }
export interface Analyzer {
  analyze: (s: Summary) => Advice[]
}

export const localRules: Analyzer = {
  analyze(s) {
    const rows: Advice[] = []
    function add(section: string, title: string, fact: string, action: string, inferred = false) {
      rows.push({ section, title, fact, action, inferred })
    }
    if (s.dups)
      add(
        'dups',
        '核对内容重复的文件',
        count(s.dups) +
          ' 组文件大小和 BLAKE3 摘要相同，按每组保留一份计算，重复内容共 ' +
          format(s.saved) +
          '。',
        '先核对项目引用、硬链接和备份用途，确认后再手动处理。实际可释放空间可能更少。',
      )
    if (s.similar)
      add(
        'similar',
        '对比相似的图片',
        count(s.similar) + ' 对图片的 64 位感知哈希相差不超过 3 位。',
        '对比原图尺寸、裁剪和清晰度。画面相似也可能是不同版本。',
        true,
      )
    if (s.copies)
      add(
        'copies',
        '检查疑似重复下载',
        count(s.copies) + ' 个名称含编号、“副本”或 “- copy” 的文件。',
        '名字只能提供线索，建议先对照完整路径和重复内容结果。',
        true,
      )
    if (s.temporary)
      add(
        'temporary',
        '复核临时文件和备份',
        count(s.temporary) + ' 项使用 .tmp、.part、.crdownload 或 .bak 扩展名。',
        '确认下载已完成、应用已关闭，并保留必要备份。这些文件可能仍在使用。',
        true,
      )
    if (s.projects)
      add(
        'projects',
        '检查项目的近期活动',
        count(s.projects) + ' 个文件夹包含项目清单或版本控制标记。',
        '根据标记推测项目类型，结合目录树内的最新修改时间判断是否值得归档。',
        true,
      )
    if (s.old)
      add(
        'old',
        '整理长期未修改的资料',
        count(s.old) + ' 个文件至少一年没有修改记录。',
        '可以按年份归档。修改时间无法说明最近是否打开过。',
      )
    if (s.empty)
      add(
        'empty',
        '检查空文件夹',
        count(s.empty) + ' 个目录在扫描时没有任何条目。',
        '软件或项目可能依赖现有目录结构，请先核实用途。',
      )
    for (const group of s.groups.filter((g) =>
      ['image', 'video', 'doc', 'archive', 'app', 'audio'].includes(g.kind),
    )) {
      const label = kinds[group.kind][0]
      add(
        group.kind,
        '按用途整理' + label,
        count(group.count) + ' 个文件按扩展名归入「' + label + '」，合计 ' + format(group.bytes) + '。',
        group.kind === 'app'
          ? '先核实哪些是独立安装包。程序目录里的可执行文件请保留在原位。'
          : '建议将下载目录中分散的' + label + '按来源或月份分组，保留项目原有的相对路径。',
        true,
      )
    }
    return rows
  },
}
