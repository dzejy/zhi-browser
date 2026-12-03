import { app, shell, dialog } from 'electron'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'

const URL_PROTOCOLS = ['http', 'https'] as const
const FILE_EXTENSIONS = ['.htm', '.html', '.shtml', '.xht', '.xhtml', '.mhtml', '.svg'] as const

const run = promisify(execFile)
let registration: Promise<void> | null = null

async function registerWindowsBrowser(): Promise<void> {
  const browser = 'HKCU\\Software\\Clients\\StartMenuInternet\\ZhiBrowser'
  const capabilities = browser + '\\Capabilities'
  const executable = process.execPath
  const args = app.isPackaged ? [] : [app.getAppPath()]
  const command = [executable, ...args, '%1'].map((arg) => '"' + arg + '"').join(' ')
  const icon = executable + ',0'
  const add = async (key: string, name: string | null, value: string): Promise<void> => {
    await run(
      'reg.exe',
      ['add', key, ...(name === null ? ['/ve'] : ['/v', name]), '/d', value, '/f'],
      { windowsHide: true }
    )
  }

  await add(browser, null, 'Zhi Browser')
  await add(capabilities, 'ApplicationName', 'Zhi Browser')
  await add(capabilities, 'ApplicationDescription', 'Zhi Browser 个人 AI 浏览器')
  await add(browser + '\\DefaultIcon', null, icon)
  await add(browser + '\\shell\\open\\command', null, command)
  for (const protocol of URL_PROTOCOLS)
    await add(capabilities + '\\URLAssociations', protocol, 'ZhiBrowserURL')
  for (const [id, title] of [
    ['ZhiBrowserURL', 'Zhi Browser URL'],
    ['ZhiBrowserHTML', 'Zhi Browser HTML 文档']
  ]) {
    const key = 'HKCU\\Software\\Classes\\' + id
    await add(key, null, title)
    await add(key + '\\DefaultIcon', null, icon)
    await add(key + '\\shell\\open\\command', null, command)
    if (id === 'ZhiBrowserURL') await add(key, 'URL Protocol', '')
  }
  for (const ext of FILE_EXTENSIONS) {
    await add(capabilities + '\\FileAssociations', ext, 'ZhiBrowserHTML')
    await add('HKCU\\Software\\Classes\\' + ext + '\\OpenWithProgids', 'ZhiBrowserHTML', '')
  }
  // Publish the candidate only after its launch commands and associations are in place.
  await add(
    'HKCU\\Software\\RegisteredApplications',
    'ZhiBrowser',
    'Software\\Clients\\StartMenuInternet\\ZhiBrowser\\Capabilities'
  )
  for (const protocol of URL_PROTOCOLS) app.setAsDefaultProtocolClient(protocol, executable, args)
}

async function requestDefaultBrowser(): Promise<void> {
  try {
    if (process.platform !== 'win32') {
      if (!URL_PROTOCOLS.every((protocol) => app.setAsDefaultProtocolClient(protocol)))
        throw new Error()
      return
    }
    await registerWindowsBrowser()
    const { response } = await dialog.showMessageBox({
      type: 'info',
      title: '设置默认浏览器',
      message: 'Zhi Browser 已注册。请在 Windows 默认应用设置中选择它。',
      buttons: ['打开设置', '稍后再说'],
      defaultId: 0,
      cancelId: 1
    })
    if (response === 0) await shell.openExternal('ms-settings:defaultapps')
  } catch {
    await dialog.showMessageBox({
      type: 'error',
      title: '设置默认浏览器',
      message: '注册或打开系统设置失败。请检查当前账户权限后重试。',
      buttons: ['关闭']
    })
  }
}

export function setAsDefaultBrowser(): Promise<void> {
  if (!registration)
    registration = requestDefaultBrowser().finally(() => {
      registration = null
    })
  return registration
}

export function isDefaultBrowser(): boolean {
  return URL_PROTOCOLS.every((protocol) => app.isDefaultProtocolClient(protocol))
}
