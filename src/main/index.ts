import { app } from 'electron'
import { join, resolve } from 'path'
import { is } from '@electron-toolkit/utils'

const isDevVariant = is.dev || !app.isPackaged
const appName = isDevVariant ? 'Zhi Browser Dev' : 'Zhi Browser'
const appModelId = isDevVariant ? 'com.zhi.browser.dev' : 'com.zhi.browser'
const userDataLeaf = app.commandLine.hasSwitch('public-profile') ? appName + ' Public' : appName

try {
  app.setName(appName)
} catch {
  /* ignore */
}

if (process.platform === 'win32') {
  app.setAppUserModelId(appModelId)
}

try {
  const appDataRoot = app.getPath('appData')
  const explicitUserData = app.commandLine.getSwitchValue('user-data-dir')
  app.setPath(
    'userData',
    explicitUserData
      ? resolve(
          explicitUserData,
          app.commandLine.hasSwitch('public-profile') ? 'public-profile' : '.'
        )
      : join(appDataRoot, userDataLeaf)
  )
} catch {
  /* ignore */
}

process.env['ZHI_BROWSER_VARIANT'] = isDevVariant ? 'dev' : 'prod'
process.env['ZHI_BROWSER_APP_NAME'] = appName

void import('./app-main')
