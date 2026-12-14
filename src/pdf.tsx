import { useState, useEffect, useRef } from 'react'
import { getDocument, GlobalWorkerOptions, type PDFDocumentProxy } from 'pdfjs-dist'
import worker from 'pdfjs-dist/build/pdf.worker.min.mjs?url'
import { ChevronLeft, ChevronRight } from 'lucide-react'
GlobalWorkerOptions.workerSrc = worker
export default function Pdf({ data }: { data: ArrayBuffer }) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const [pdf, set] = useState<PDFDocumentProxy>(),
    [page, go] = useState(1),
    [error, fail] = useState(false)
  useEffect(() => {
    const task = getDocument({ data, isEvalSupported: false, useSystemFonts: true })
    task.promise.then(set).catch(() => fail(true))
    return () => {
      void task.destroy()
    }
  }, [data])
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
        const viewport = p.getViewport({ scale: Math.min(2.2, 2300 / Math.max(base.width, base.height)) })
        c.width = viewport.width
        c.height = viewport.height
        const task = p.render({ canvas: c, viewport })
        cancel = () => task.cancel()
        c.parentElement?.scrollTo(0, 0)
        return task.promise
      })
      .catch(() => {
        if (!stop) fail(true)
      })
    return () => {
      stop = true
      cancel()
    }
  }, [pdf, page])
  if (error) return <p>无法读取此 PDF，请用系统程序打开</p>
  return (
    <div className="pdf">
      <canvas ref={canvas} />
      <div className="row">
        <button disabled={page <= 1} onClick={() => go(page - 1)}>
          <ChevronLeft />
        </button>
        {page} / {pdf?.numPages || '…'}
        <button disabled={!pdf || page >= pdf.numPages} onClick={() => go(page + 1)}>
          <ChevronRight />
        </button>
      </div>
    </div>
  )
}
