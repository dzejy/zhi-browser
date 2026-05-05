import type { Session } from 'electron'

type BeforeRequestResult =
  | Electron.CallbackResponse
  | { response: Electron.CallbackResponse; stop: boolean }
  | null
  | undefined

type BeforeSendHeadersResult = Electron.BeforeSendResponse | null | undefined
type HeadersReceivedResult = Electron.HeadersReceivedResponse | null | undefined

type BeforeRequestHandler = (
  details: Electron.OnBeforeRequestListenerDetails
) => BeforeRequestResult
type BeforeSendHeadersHandler = (
  details: Electron.OnBeforeSendHeadersListenerDetails
) => BeforeSendHeadersResult
type HeadersReceivedHandler = (
  details: Electron.OnHeadersReceivedListenerDetails
) => HeadersReceivedResult

const routers = new WeakMap<Session, WebRequestRouter>()

function isStoppedBeforeRequest(
  result: BeforeRequestResult
): result is { response: Electron.CallbackResponse; stop: boolean } {
  return Boolean(
    result &&
      typeof result === 'object' &&
      'response' in result &&
      'stop' in result &&
      result.stop
  )
}

export class WebRequestRouter {
  private readonly session: Session
  private beforeRequestHandlers: BeforeRequestHandler[] = []
  private beforeSendHeadersHandlers: BeforeSendHeadersHandler[] = []
  private headersReceivedHandlers: HeadersReceivedHandler[] = []
  private installed = false

  constructor(session: Session) {
    this.session = session
  }

  install(): void {
    if (this.installed) return
    this.installed = true

    this.session.webRequest.onBeforeRequest((details, callback) => {
      try {
        for (const handler of this.beforeRequestHandlers) {
          const result = handler(details)
          if (!result) continue

          if (isStoppedBeforeRequest(result)) {
            callback(result.response)
            return
          }

          if (result.cancel || result.redirectURL) {
            callback(result)
            return
          }
        }
        callback({ cancel: false })
      } catch {
        callback({ cancel: false })
      }
    })

    this.session.webRequest.onBeforeSendHeaders((details, callback) => {
      try {
        let response: Electron.BeforeSendResponse = { cancel: false }
        let currentHeaders = details.requestHeaders
        for (const handler of this.beforeSendHeadersHandlers) {
          const result = handler({ ...details, requestHeaders: currentHeaders })
          if (!result) continue
          if (result.cancel) {
            callback(result)
            return
          }
          if (result.requestHeaders) {
            currentHeaders = normalizeRequestHeaders(result.requestHeaders)
            response = { ...response, requestHeaders: currentHeaders }
          }
        }
        callback(response)
      } catch {
        callback({ cancel: false })
      }
    })

    this.session.webRequest.onHeadersReceived((details, callback) => {
      try {
        let response: Electron.HeadersReceivedResponse = { cancel: false }
        let currentHeaders = details.responseHeaders
        for (const handler of this.headersReceivedHandlers) {
          const result = handler({ ...details, responseHeaders: currentHeaders })
          if (!result) continue
          if (result.cancel) {
            callback(result)
            return
          }
          if (result.responseHeaders) {
            currentHeaders = normalizeResponseHeaders(result.responseHeaders)
            response = { ...response, responseHeaders: currentHeaders }
          }
          if (result.statusLine) {
            response = { ...response, statusLine: result.statusLine }
          }
        }
        callback(response)
      } catch {
        callback({ cancel: false })
      }
    })
  }

  addBeforeRequestHandler(handler: BeforeRequestHandler): () => void {
    this.install()
    this.beforeRequestHandlers.push(handler)
    return () => {
      this.beforeRequestHandlers = this.beforeRequestHandlers.filter((item) => item !== handler)
    }
  }

  addBeforeSendHeadersHandler(handler: BeforeSendHeadersHandler): () => void {
    this.install()
    this.beforeSendHeadersHandlers.push(handler)
    return () => {
      this.beforeSendHeadersHandlers = this.beforeSendHeadersHandlers.filter(
        (item) => item !== handler
      )
    }
  }

  addHeadersReceivedHandler(handler: HeadersReceivedHandler): () => void {
    this.install()
    this.headersReceivedHandlers.push(handler)
    return () => {
      this.headersReceivedHandlers = this.headersReceivedHandlers.filter((item) => item !== handler)
    }
  }
}

function normalizeRequestHeaders(
  headers: Record<string, string | string[]>
): Record<string, string> {
  const normalized: Record<string, string> = {}
  for (const [key, value] of Object.entries(headers)) {
    normalized[key] = Array.isArray(value) ? value.join(', ') : value
  }
  return normalized
}

function normalizeResponseHeaders(
  headers: Record<string, string | string[]>
): Record<string, string[]> {
  const normalized: Record<string, string[]> = {}
  for (const [key, value] of Object.entries(headers)) {
    normalized[key] = Array.isArray(value) ? value : [value]
  }
  return normalized
}

export function getWebRequestRouter(session: Session): WebRequestRouter {
  let router = routers.get(session)
  if (!router) {
    router = new WebRequestRouter(session)
    routers.set(session, router)
  }
  return router
}
