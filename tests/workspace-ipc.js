// Fixture IPC only. Never read, write or launch native files in the browser test.
const left = rootDir + '\\Left',
  right = rootDir + '\\Right',
  gallery = rootDir + '\\Gallery',
  zip = left + '\\assets.zip!/'
const files = {
  [left]: ['Notes', 'Photo', 'RustKit', 'assets.zip', 'common.md', 'copy.txt', 'diff.txt', 'other.txt'],
  [left + '\\Photo']: ['sample.txt'],
  [right]: ['Inbox', 'common.md', 'diff.txt', 'move.txt', 'only.txt'],
  [gallery]: Array.from({ length: 320 }, (_, i) => 'Pics-' + String(i).padStart(4, '0')),
  [zip]: ['notes', 'source', 'cover.png'],
  [zip + 'source']: ['main.rs'],
  [zip + 'notes']: ['readme.md'],
}
window.ops = []
window.extractions = []
window.undos = 0
window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} }
window.__TAURI_INTERNALS__ = {
  metadata: { currentWindow: { label: 'main' } },
  transformCallback: () => 1,
  async invoke(cmd, arg) {
    switch (cmd) {
      case 'places':
        return { quick: [{ name: 'Left', path: left }], drives: [] }
      case 'startup_target':
        return []
      case 'progress':
        return {}
      case 'browse': {
        const { path, term, offset } = arg.query
        const names = (
          path == zip && term ? ['notes/readme.md', 'source/main.rs'] : files[path] || []
        ).filter((n) => n.includes(term))
        const items = names.slice(offset, offset + 120).map((n) => {
          const ext = n.includes('.') ? n.split('.').at(-1) : ''
          const kind = { rs: 'code', md: 'doc', txt: 'doc', zip: 'archive', png: 'image' }[ext] || 'folder'
          return {
            path: path + (path.endsWith('/') ? '' : path.includes('!/') ? '/' : '\\') + n,
            kind,
            name: n.split('/').at(-1),
            ext,
            mtime: 1700000000000000000,
            bytes: 543,
          }
        })
        return { count: names.length, items, counts: {}, errors: 0, path }
      }
      case 'archive_folders':
        return ['', 'source', 'notes']
      case 'folder_cover':
        return {
          badge: arg.path.endsWith('Kit') ? 'Rust' : arg.path.endsWith('Notes') ? 'PDF · MD' : '',
          images: /Photo|Pics-/.test(arg.path) ? [arg.path + '\\1.png', arg.path + '\\2.png'] : [],
          version: '1',
        }
      case 'preview':
        return arg.mode.startsWith('text')
          ? new TextEncoder().encode(arg.path.endsWith('rs') ? 'fn main() {}' : '# Hello Qixu ZIP').buffer
          : await (await fetch('/cover.png')).arrayBuffer()
      case 'compare_dirs': {
        const entry = { kind: 'doc', bytes: 20, mtime: 1700000000000000000 }
        const items = ['common.md', 'diff.txt', 'move.txt'].map((name) => ({
          name,
          left: name === 'move.txt' ? null : entry,
          right: entry,
          status: name === 'move.txt' ? '仅右侧' : '属性相同',
        }))
        return { left_count: 2, right_count: 3, total: 3, left_bytes: 40, right_bytes: 60, items }
      }
      case 'compare_content':
        return arg.names.map((name) => ({ name, equal: name === 'common.md' }))
      case 'undo_op':
        window.undos++
        return { summary: '撤销成功' }
      case 'pick':
        return right
      case 'extract_zip':
        extractions.push(arg.req)
        return
      case 'check_conflicts':
        return []
      case 'start_file_op':
        ops.push(arg.req)
        return '1'
    }
  },
}
