export const DNR_MAX_RULE_FILE_BYTES = 16 * 1024 * 1024
export const DNR_MAX_DYNAMIC_RULES_PER_EXTENSION = 5000

export const CHROME_TO_ELECTRON_RESOURCE_TYPES: Record<string, Electron.OnBeforeRequestListenerDetails['resourceType']> = {
  main_frame: 'mainFrame',
  sub_frame: 'subFrame',
  stylesheet: 'stylesheet',
  script: 'script',
  image: 'image',
  font: 'font',
  object: 'object',
  xmlhttprequest: 'xhr',
  ping: 'ping',
  csp_report: 'cspReport',
  media: 'media',
  websocket: 'webSocket',
  other: 'other'
}

export const DNR_SUPPORTED_ACTION_TYPES = new Set([
  'allow',
  'block',
  'redirect',
  'upgradeScheme',
  'modifyHeaders'
])

export const DNR_SEPARATOR_PATTERN = '[^A-Za-z0-9_.%-]'
