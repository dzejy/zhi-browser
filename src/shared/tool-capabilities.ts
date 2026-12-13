/** A hash route picks the view. Only main can grant a role to its WebContents. */
export const ROLE_ARGUMENT = '--zhi-ui-role='
export const TOOL_CAPABILITIES = {
  capture: {
    onScreenshotSource: 'screenshot:source',
    screenshotGetSource: 'screenshot:get-source',
    screenshotComplete: 'screenshot:complete',
    screenshotCancel: 'screenshot:cancel'
  },
  pin: {
    pinImageClose: 'pin-image:close',
    pinImageGetData: 'pin-image:get-data',
    onPinImageData: 'pin-image:data'
  },
  note: {
    quickNoteClose: 'quick-note:close',
    quickNoteCreate: 'quick-note:create',
    quickNoteDelete: 'quick-note:delete',
    quickNoteFlushBeforeClose: 'quick-note:flush-before-close',
    quickNoteSave: 'quick-note:save',
    quickNoteGetAll: 'quick-note:get-all'
  },
  shortcuts: {
    shortcutsCloseSettings: 'shortcuts:close-settings',
    shortcutsGetAll: 'shortcuts:getAll',
    shortcutsSetRecording: 'shortcuts:recording',
    shortcutsToggle: 'shortcuts:toggle',
    shortcutsUpdate: 'shortcuts:update'
  },
  command: {
    bookmarksGetAll: 'bookmarks:getAll',
    historyGetAll: 'history:getAll',
    getBrowserState: 'browser:get-state',
    commandPaletteClose: 'command-palette:close',
    commandPaletteGetCustom: 'command-palette:get-custom',
    commandPaletteExecuteCustom: 'command-palette:execute-custom',
    openUrl: 'tab:open-url',
    createTab: 'tab:create',
    closeTab: 'tab:close',
    switchTab: 'tab:switch',
    restoreClosed: 'tab:restore-closed',
    screenshotOpen: 'screenshot:open',
    screenshotLongCapture: 'screenshot:long-capture',
    translatePage: 'translate:page',
    toggleDarkMode: 'darkMode:toggle',
    readerEnter: 'reader:enter',
    proxyStatus: 'proxy:status',
    proxyToggle: 'proxy:toggle',
    toggleDevTools: 'tab:toggle-devtools',
    showPanel: 'panel:show',
    quickNoteToggle: 'quick-note:toggle',
    hibernationHibernateOthers: 'hibernation:hibernate-others'
  }
} as const
export type ToolRole = keyof typeof TOOL_CAPABILITIES
export type AppRole = 'shell' | 'panel' | ToolRole
export function bridgeFor<T extends Record<string, unknown>>(
  api: T & Record<{ [R in ToolRole]: keyof (typeof TOOL_CAPABILITIES)[R] }[ToolRole], unknown>,
  role: string | undefined
): Partial<T> {
  if (role === 'shell' || role === 'panel') return api
  if (!role || !Object.hasOwn(TOOL_CAPABILITIES, role)) return {}
  return Object.fromEntries(
    Object.keys(TOOL_CAPABILITIES[role as ToolRole]).map((key) => [key, api[key]])
  ) as Partial<T>
}
