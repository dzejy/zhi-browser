function renderInlineMarkdown(text: string, keyPrefix: string): React.ReactNode[] {
  return text
    .split(/(\[[^\]]+\]\([^)]+\)|`[^`]+`|\*\*[^*]+\*\*|\*[^*\n]+\*)/g)
    .filter(Boolean)
    .flatMap((part, index): React.ReactNode[] => {
      const key = `${keyPrefix}-inline-${index}`
      const linkMatch = part.match(/^\[([^\]]+)\]\(([^)]+)\)$/)
      if (linkMatch) {
        const href = linkMatch[2]
        const safeHref = /^https?:\/\//i.test(href) ? href : undefined
        return [
          safeHref ? (
            <a
              key={key}
              href={safeHref}
              onClick={(event) => {
                event.preventDefault()
                window.api.openUrl(safeHref, false)
              }}
            >
              {linkMatch[1]}
            </a>
          ) : (
            linkMatch[1]
          )
        ]
      }

      if (part.startsWith('`') && part.endsWith('`')) {
        return [<code key={key}>{part.slice(1, -1)}</code>]
      }

      if (part.startsWith('**') && part.endsWith('**')) {
        return [<strong key={key}>{part.slice(2, -2)}</strong>]
      }

      if (part.startsWith('*') && part.endsWith('*')) {
        return [<em key={key}>{part.slice(1, -1)}</em>]
      }

      return part.split('\n').flatMap((piece, pieceIndex): React.ReactNode[] => {
        if (pieceIndex === 0) return [piece]
        return [<br key={`${key}-br-${pieceIndex}`} />, piece]
      })
    })
}

export function renderMarkdownMessage(content: string): React.ReactNode {
  const blocks: React.ReactNode[] = []
  const lines = content.split('\n')
  let paragraph: string[] = []
  let index = 0

  const flushParagraph = (): void => {
    if (paragraph.length === 0) return
    const blockIndex = blocks.length
    blocks.push(
      <p key={`p-${blockIndex}`}>{renderInlineMarkdown(paragraph.join('\n'), `p-${blockIndex}`)}</p>
    )
    paragraph = []
  }

  while (index < lines.length) {
    const line = lines[index]
    const trimmed = line.trim()

    if (!trimmed) {
      flushParagraph()
      index += 1
      continue
    }

    if (trimmed.startsWith('```')) {
      flushParagraph()
      const codeLines: string[] = []
      index += 1
      while (index < lines.length && !lines[index].trim().startsWith('```')) {
        codeLines.push(lines[index])
        index += 1
      }
      if (index < lines.length) index += 1
      blocks.push(
        <pre key={`code-${blocks.length}`}>
          <code>{codeLines.join('\n')}</code>
        </pre>
      )
      continue
    }

    const headingMatch = line.match(/^(#{1,6})\s+(.+)$/)
    if (headingMatch) {
      flushParagraph()
      const blockIndex = blocks.length
      const headingContent = renderInlineMarkdown(headingMatch[2], `h-${blockIndex}`)
      const headingLevel = Math.min(headingMatch[1].length, 4)
      if (headingLevel === 1) {
        blocks.push(<h1 key={`h-${blockIndex}`}>{headingContent}</h1>)
      } else if (headingLevel === 2) {
        blocks.push(<h2 key={`h-${blockIndex}`}>{headingContent}</h2>)
      } else if (headingLevel === 3) {
        blocks.push(<h3 key={`h-${blockIndex}`}>{headingContent}</h3>)
      } else {
        blocks.push(<h4 key={`h-${blockIndex}`}>{headingContent}</h4>)
      }
      index += 1
      continue
    }

    if (/^\s*[-*]\s+/.test(line)) {
      flushParagraph()
      const items: string[] = []
      const blockIndex = blocks.length
      while (index < lines.length && /^\s*[-*]\s+/.test(lines[index])) {
        items.push(lines[index].replace(/^\s*[-*]\s+/, ''))
        index += 1
      }
      blocks.push(
        <ul key={`ul-${blockIndex}`}>
          {items.map((item, itemIndex) => (
            <li key={`ul-${blockIndex}-${itemIndex}`}>
              {renderInlineMarkdown(item, `ul-${blockIndex}-${itemIndex}`)}
            </li>
          ))}
        </ul>
      )
      continue
    }

    if (/^\s*\d+\.\s+/.test(line)) {
      flushParagraph()
      const items: string[] = []
      const blockIndex = blocks.length
      while (index < lines.length && /^\s*\d+\.\s+/.test(lines[index])) {
        items.push(lines[index].replace(/^\s*\d+\.\s+/, ''))
        index += 1
      }
      blocks.push(
        <ol key={`ol-${blockIndex}`}>
          {items.map((item, itemIndex) => (
            <li key={`ol-${blockIndex}-${itemIndex}`}>
              {renderInlineMarkdown(item, `ol-${blockIndex}-${itemIndex}`)}
            </li>
          ))}
        </ol>
      )
      continue
    }

    if (/^\s*>\s?/.test(line)) {
      flushParagraph()
      const quoteLines: string[] = []
      while (index < lines.length && /^\s*>\s?/.test(lines[index])) {
        quoteLines.push(lines[index].replace(/^\s*>\s?/, ''))
        index += 1
      }
      const blockIndex = blocks.length
      blocks.push(
        <blockquote key={`quote-${blockIndex}`}>
          {renderInlineMarkdown(quoteLines.join('\n'), `quote-${blockIndex}`)}
        </blockquote>
      )
      continue
    }

    paragraph.push(line)
    index += 1
  }

  flushParagraph()
  return <div className="ai-markdown">{blocks}</div>
}
