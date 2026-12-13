import { ipcMain as electronIPC, type IpcMainEvent, type IpcMainInvokeEvent } from 'electron'
import { validArguments, type InvokeChannel, type SendChannel } from '../shared/ipc-validation'

function rejection(error: unknown): Error {
  // Domain errors may already be safe, actionable UI messages. Don't pass on an
  // exception stack, file path, remote response, credential or address.
  const text = error instanceof Error ? error.message : ''
  return new Error(
    /^[\u3400-\u9fff\u3000-\u303f，。：、（）！\s]{2,90}$/.test(text)
      ? text
      : '操作未完成，请检查设置或稍后重试'
  )
}
function logFailure(channel: SendChannel): void {
  console.warn('[IPC]', channel, '操作未完成')
}

// Keep the synchronous return path used by the sandboxed user-script bootstrap.
// Never forward an arbitrary exception or uncaught asynchronous event failure.
export const ipcMain = {
  handle<T extends unknown[]>(
    channel: InvokeChannel,
    handler: (event: IpcMainInvokeEvent, ...args: T) => unknown,
    authorize?: (event: IpcMainInvokeEvent, channel: InvokeChannel) => boolean
  ): void {
    electronIPC.handle(channel, (event, ...args: T) => {
      if (authorize && !authorize(event, channel)) throw new Error('此操作只能从浏览器管理界面发起')
      if (!validArguments(channel, args)) throw new Error('请求参数无效')
      try {
        const value = handler(event, ...args)
        if (value instanceof Promise)
          return value.catch((error) => {
            throw rejection(error)
          })
        return value
      } catch (error) {
        throw rejection(error)
      }
    })
  },
  on<T extends unknown[]>(
    channel: SendChannel,
    handler: (event: IpcMainEvent, ...args: T) => unknown
  ): void {
    electronIPC.on(channel, (event, ...args: T) => {
      if (!validArguments(channel, args)) {
        if (channel === 'userscript:prepare') event.returnValue = null
        return
      }
      try {
        const value = handler(event, ...args)
        if (value instanceof Promise) void value.catch(() => logFailure(channel))
      } catch {
        if (channel === 'userscript:prepare') event.returnValue = null
        logFailure(channel)
      }
    })
  }
}
