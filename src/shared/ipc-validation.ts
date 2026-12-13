import type { PreloadAPI } from './preload-api'
import type { ChannelMethods } from './ipc-schema'
import { invokeChannels, sendChannels } from './ipc-schema'

export type InvokeChannel = keyof typeof invokeChannels
export type SendChannel = keyof typeof sendChannels
export type InvokeResult<C extends InvokeChannel> = C extends 'gesture:getConfig'
  ? { patterns: Awaited<ReturnType<PreloadAPI['gestureGetConfig']>>; superDrag: boolean } | null
  : C extends keyof ChannelMethods
    ? Awaited<ReturnType<PreloadAPI[ChannelMethods[C]]>>
    : unknown
export type Channel = InvokeChannel | SendChannel
export const descriptors = { ...invokeChannels, ...sendChannels }
type InputKind = (typeof descriptors)[Channel][number]
type InputType<K> = K extends `${infer T}?`
  ? InputType<T> | undefined
  : K extends 'strings'
    ? string[]
    : K extends 'records'
      ? object[]
      : K extends 'record'
        ? object
        : K extends 'string'
          ? string
          : K extends 'boolean'
            ? boolean
            : number

type Args<T> = T extends readonly [infer First, ...infer Rest]
  ? First extends `${string}?`
    ? [InputType<First>?, ...Args<Rest>]
    : [InputType<First>, ...Args<Rest>]
  : []
export type ChannelArguments<C extends Channel> = Args<(typeof descriptors)[C]>

function record(value: unknown): value is Record<string, unknown> {
  return (
    value !== null &&
    typeof value === 'object' &&
    !Array.isArray(value) &&
    !ArrayBuffer.isView(value) &&
    !Object.hasOwn(value, '__proto__')
  )
}

function matches(input: unknown, kind: InputKind): boolean {
  if (input === undefined && kind.endsWith('?')) return true
  switch (kind.replace(/\?$/, '')) {
    case 'number':
      return typeof input === 'number' && Number.isFinite(input)
    case 'string':
      return typeof input === 'string'
    case 'boolean':
      return typeof input === 'boolean'
    case 'record':
      return record(input)
    case 'records':
      return Array.isArray(input) && input.every(record)
    case 'strings':
      return Array.isArray(input) && input.every((value) => typeof value === 'string')
    default:
      return false
  }
}

// Transport validation precedes each handler's identity, ownership, bounds
// and feature-specific checks. Unknown channels and surplus arguments fail closed.
export function validArguments(channel: Channel, args: unknown[]): boolean {
  if (!Object.hasOwn(descriptors, channel)) return false
  const spec: readonly InputKind[] = descriptors[channel]
  if (args.length > spec.length || !spec.every((kind, i) => matches(args[i], kind))) return false
  const first = args[0]
  if (!record(first)) return true
  if (channel === 'ui:set-layout')
    return Number.isFinite(first.pageTop) && Number.isFinite(first.uiViewHeight)
  if (channel === 'tab:create')
    return (
      (first.url === undefined || typeof first.url === 'string') &&
      (first.foreground === undefined || typeof first.foreground === 'boolean')
    )
  if (channel === 'tab:open-url') return typeof first.url === 'string'
  if (channel === 'tab:set-all-menu-section-title') return typeof first.label === 'string'
  if (channel.startsWith('tab:'))
    return (
      typeof first.tabId === 'string' &&
      (channel !== 'tab:load-url' || typeof first.url === 'string')
    )
  return true
}
