import { useState, useEffect, useRef } from 'react'
// Older WebView2 installations lack Uint8Array.toHex in both the page and worker.
import { getDocument, GlobalWorkerOptions, type PDFDocumentProxy } from 'pdfjs-dist/legacy/build/pdf.mjs'
import worker from 'pdfjs-dist/legacy/build/pdf.worker.min.mjs?url'
import { ChevronLeft, ChevronRight } from 'lucide-react'
GlobalWorkerOptions.workerSrc = worker
export default function Pdf({ data, pane = false }: { data: ArrayBuffer; pane?: boolean }) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const [pdf, set] = useState<PDFDocumentProxy>(),
    [page, go] = useState(1),
    [error, fail] = useState('')
  useEffect(() => {
    let active = true
    const task = getDocument({
      data,
      isEvalSupported: false,
      useSystemFonts: true,
      canvasMaxAreaInBytes: pane ? 16 * 1024 * 1024 : -1,
    })
    task.promise
      .then((doc) => {
        if (active) set(doc)
      })
      .catch((reason) => {
        if (active) fail(String(reason))
      })
    return () => {
      active = false
      void task.destroy().catch(() => {})
    }
  }, [data, pane])
  useEffect(() => {
    if (!pdf) return
    let stop = false,
      cancel = () => {}
    pdf
      .getPage(page)
      .then((p) => {
        if (stop || !canvas.current) return
        const c = canvas.current
        const base = p.getViewport({ scale: 1 })
        const viewport = p.getViewport({
          scale: Math.min(2.2, (pane ? 1200 : 2300) / Math.max(base.width, base.height)),
        })
        c.width = viewport.width
        c.height = viewport.height
        const task = p.render({ canvas: c, viewport })
        cancel = () => {
          task.cancel()
          p.cleanup()
        }
        c.parentElement?.scrollTo(0, 0)
        return task.promise
      })
      .catch((reason) => {
        if (!stop) fail(String(reason))
      })
    return () => {
      stop = true
      cancel()
    }
  }, [pdf, page, pane])
  if (error) return <p title={error}>无法读取此 PDF，请用系统程序打开</p>
  return (
    <div className="pdf">
      <div className="pdfPage">
        <canvas key={page} ref={canvas} />
      </div>
      <div className="row">
        <button title="上一页" disabled={page <= 1} onClick={() => go(page - 1)}>
          <ChevronLeft />
        </button>
        {page} / {pdf?.numPages || '…'}
        <button title="下一页" disabled={!pdf || page >= pdf.numPages} onClick={() => go(page + 1)}>
          <ChevronRight />
        </button>
      </div>
    </div>
  )
}
