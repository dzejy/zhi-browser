export interface AIMessage {
  role: 'system' | 'user' | 'assistant'
  content: string
}

export interface AIRequest {
  messages: AIMessage[]
  temperature?: number
  stream?: boolean
}

export interface AIResponse {
  success: boolean
  text?: string
  error?: string
  sources?: string[]
}

export interface AIProfileSummary {
  id: string
  name: string
}

export interface AIStatus {
  enabled: boolean
  configured: boolean
}

export interface ExtractedPageContent {
  title: string
  url: string
  text: string
  selection: string
  excerpt: string
}

export type AISelectionAction =
  | 'explain-selection'
  | 'translate-selection'
  | 'summarize-selection'
  | 'ask-selection'

export type ResearchAction =
  | 'extract'
  | 'markdown'
  | 'tables'
  | 'compare'
  | 'selection'
  | 'screenshot'
  | 'context'
export interface PageReference {
  id: string
  url: string
  webContentsId: number
}
export interface ResearchInput {
  action: ResearchAction
  pages: PageReference[]
  question?: string
  note?: { id: string; updatedAt: number }
  imageId?: string
  selection?: string
  localOnly?: boolean
}
export type AIImageDraft = { id: string; preview: string; page: PageReference }
export type AIStart =
  | AISelectionAction
  | { type: 'choose-tabs'; ids: string[] }
  | { type: 'preview'; draft: AIImageDraft }
export function localEndpoint(baseUrl: string): boolean {
  try {
    const url = new URL(baseUrl)
    return (
      ['http:', 'https:'].includes(url.protocol) &&
      ['localhost', '127.0.0.1', '[::1]'].includes(url.hostname)
    )
  } catch {
    return false
  }
}
export function aiConfigured(
  ai: { baseUrl: string; model: string; apiKey?: string },
  hasKey = !!ai.apiKey
): boolean {
  if (!ai.model?.trim() || !ai.baseUrl?.trim() || !URL.canParse(ai.baseUrl)) return false
  const target = new URL(ai.baseUrl)
  return (
    ['http:', 'https:'].includes(target.protocol) &&
    !target.username &&
    !target.password &&
    (hasKey || localEndpoint(ai.baseUrl))
  )
}
