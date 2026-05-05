import { dialog } from 'electron'
import type { InstallManifest, PermissionRisk } from './crx-validator'

interface PermissionPromptInput {
  manifest: InstallManifest
  risk: PermissionRisk
  sourceLabel: string
}

export async function confirmExtensionInstall(input: PermissionPromptInput): Promise<boolean> {
  const { manifest, risk, sourceLabel } = input
  const permissionLines = [...manifest.permissions, ...manifest.hostPermissions]
  const detail = [
    `来源：${sourceLabel}`,
    `版本：${manifest.version}`,
    manifest.description ? `描述：${manifest.description}` : '',
    '',
    `风险等级：${risk.level.toUpperCase()} (${risk.score})`,
    risk.warnings.length ? `提示：${risk.warnings.join('；')}` : '提示：未发现高敏权限',
    '',
    `权限：${permissionLines.join(', ') || '无'}`
  ]
    .filter(Boolean)
    .join('\n')

  const result = await dialog.showMessageBox({
    type: risk.level === 'high' ? 'warning' : 'question',
    title: '安装扩展',
    message: `安装「${manifest.name}」到 Zhi？`,
    detail,
    buttons: ['安装', '取消'],
    defaultId: 0,
    cancelId: 1,
    noLink: true
  })

  return result.response === 0
}
