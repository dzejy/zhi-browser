import { useState } from 'react'

export interface ExtensionInfo {
  id: string
  name: string
  version: string
  description: string
  enabled: boolean
  path: string
  url: string
  icons: Record<string, string>
  hasPopup: boolean
  hasOptions: boolean
  popupUrl: string
  optionsUrl: string
  permissions: string[]
  hostPermissions: string[]
  installedAt: number
  source: 'local' | 'crx' | 'webstore'
}

interface ExtensionCardProps {
  extension: ExtensionInfo
  selected: boolean
  onSelect: (id: string) => void
  onToggle: (id: string, enabled: boolean) => void
}

function getIconPath(extension: ExtensionInfo): string {
  return extension.icons['128'] || extension.icons['48'] || extension.icons['32'] || extension.icons['16'] || ''
}

function getSourceLabel(source: ExtensionInfo['source']): string {
  if (source === 'webstore') return '商店'
  if (source === 'crx') return 'CRX'
  return '本地'
}

export function ExtensionCard({ extension, selected, onSelect, onToggle }: ExtensionCardProps): React.JSX.Element {
  const iconPath = getIconPath(extension)
  const iconUrl = iconPath ? `${extension.url}${iconPath}` : ''
  const [failedIcon, setFailedIcon] = useState('')
  return (
    <article
      className={`ext-card ${selected ? 'is-selected' : ''} ${!extension.enabled ? 'is-disabled' : ''}`}
    >
      <button className="ext-card-open" onClick={() => onSelect(extension.id)} aria-expanded={selected} aria-label={`查看 ${extension.name} 详情`}>
      <div className="ext-card-icon">
        {iconUrl && failedIcon !== iconUrl ? (
          <img src={iconUrl} alt="" onError={() => setFailedIcon(iconUrl)} />
        ) : (
          <span>{extension.name.slice(0, 1).toUpperCase()}</span>
        )}
      </div>
      <div className="ext-card-body">
        <div className="ext-card-title-row">
          <strong>{extension.name}</strong>
          <em>v{extension.version}</em>
          <span>{getSourceLabel(extension.source)}</span>
        </div>
        <p>{extension.description || '无描述'}</p>
      </div>
      </button>
      <label className="ext-switch" onClick={(event) => event.stopPropagation()}>
        <input type="checkbox" aria-label={`启用 ${extension.name}`} checked={extension.enabled} onChange={() => onToggle(extension.id, extension.enabled)} />
        <span />
      </label>
    </article>
  )
}
