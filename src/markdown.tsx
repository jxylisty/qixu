import Markdown from 'react-markdown'
import gfm from 'remark-gfm'
export default function Md({ text }: { text: string }) {
  return (
    <Markdown
      remarkPlugins={[gfm]}
      skipHtml
      components={{
        a: ({ children }) => <span className="link">{children}</span>,
        img: ({ alt }) => <em>{alt}</em>,
      }}
    >
      {text}
    </Markdown>
  )
}
