import YAML from 'yaml'

export function generateConfig(options: {
  mixedPort: number
  apiPort: number
  secret: string
  subscriptionContent: string
}): string {
  const input = options.subscriptionContent.trim()
  let parsed: unknown
  try {
    parsed = YAML.parse(input)
    // YAML may begin with comments, document markers, or any supported key.
    if (typeof parsed === 'string' && /^[\w+/=\s-]+$/.test(input)) {
      parsed = YAML.parse(Buffer.from(input, 'base64').toString('utf8'))
    }
  } catch {
    throw new Error('无法解析代理订阅，请检查 YAML 或 Base64 内容')
  }
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed))
    throw new Error('订阅缺少代理配置')
  const config = parsed as Record<string, unknown>
  const providers = config['proxy-providers']
  if (
    !(Array.isArray(config.proxies) && config.proxies.length) &&
    !(Array.isArray(config.rules) && config.rules.length) &&
    !(
      providers &&
      typeof providers === 'object' &&
      !Array.isArray(providers) &&
      Object.keys(providers).length
    )
  ) {
    throw new Error('订阅未包含代理节点、节点提供者或路由规则')
  }

  // A browser proxy must not install a system tunnel or expose a management UI.
  for (const key of [
    'external-ui',
    'external-ui-url',
    'external-controller-tls',
    'external-controller-pipe',
    'external-controller-unix',
    'redir-port',
    'tproxy-port',
    'listeners',
    'port',
    'socks-port',
    'interface-name'
  ])
    delete config[key]
  config['tun'] = { enable: false }
  config['mixed-port'] = options.mixedPort
  config['external-controller'] = `127.0.0.1:${options.apiPort}`
  config['secret'] = options.secret
  config['mode'] = 'rule'
  config['log-level'] = 'warning'
  config['allow-lan'] = false

  if (!config['dns']) {
    config['dns'] = {
      enable: true,
      'enhanced-mode': 'fake-ip',
      nameserver: ['https://dns.alidns.com/dns-query', 'https://doh.pub/dns-query'],
      fallback: ['https://dns.google/dns-query', 'https://cloudflare-dns.com/dns-query'],
      'fallback-filter': {
        geoip: true,
        'geoip-code': 'CN'
      }
    }
  }

  return YAML.stringify(config)
}
