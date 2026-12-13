import { useCallback, useEffect, useState } from 'react'
import {
  actions,
  type LocalMetrics as Sample,
  type MetricAction
} from '../../../shared/local-metrics'

export default function LocalMetrics({
  enabled,
  change
}: {
  enabled: boolean
  change: (enabled: boolean) => void
}): React.JSX.Element {
  const [sample, setSample] = useState<Sample | null>(null)
  const [status, setStatus] = useState('')
  const refresh = useCallback(async () => {
    try {
      setSample(enabled ? await window.api.readMetrics() : null)
    } catch {
      setStatus('暂时无法读取统计')
    }
  }, [enabled])
  useEffect(() => {
    void refresh()
  }, [refresh])
  return (
    <section className="sl-metrics">
      <h4 className="settings-group-title">使用与性能</h4>
      <label className="settings-row sl-option">
        <span>仅在本机统计</span>
        <input
          type="checkbox"
          role="switch"
          checked={enabled}
          onChange={(e) => {
            setStatus('')
            change(e.target.checked)
          }}
        />
      </label>
      <p>
        只累计功能次数、界面点击和性能数值。无痕浏览时暂停，不记录网址、网页内容或输入，不上传。关闭后保留已统计的数据。
      </p>
      {enabled && sample && (
        <>
          <dl>
            <div>
              <dt>界面点击</dt>
              <dd>{sample.clicks} 次</dd>
            </div>
            <div>
              <dt>上次启动</dt>
              <dd>{sample.starts ? sample.startupMs + ' ms' : '下次启动后记录'}</dd>
            </div>
            <div>
              <dt>平均加载</dt>
              <dd>
                {sample.loads ? Math.round(sample.loadTotalMs / sample.loads) + ' ms' : '暂无'}
              </dd>
            </div>
            <div>
              <dt>内存 / 峰值</dt>
              <dd>
                {sample.lastMemoryMiB} / {sample.peakMemoryMiB} MiB
              </dd>
            </div>
            <div>
              <dt>加载失败</dt>
              <dd>{sample.failures} 次</dd>
            </div>
            <div>
              <dt>网页异常退出</dt>
              <dd>{sample.crashes} 次</dd>
            </div>
            {Object.entries(sample.use)
              .sort((a, b) => b[1] - a[1])
              .map(([k, n]) => (
                <div key={k}>
                  <dt>{actions[k as MetricAction]}</dt>
                  <dd>{n} 次</dd>
                </div>
              ))}
          </dl>
        </>
      )}
      <div className="sl-line">
        {enabled && <button onClick={() => void refresh()}>刷新统计</button>}
        <button
          onClick={async () => {
            const cleared = await window.api.clearMetrics().catch(() => false)
            setStatus(cleared ? '统计已清空' : '清空失败，请检查存储权限')
            if (cleared) await refresh()
          }}
        >
          清空统计
        </button>
        <span role="status">{status}</span>
      </div>
    </section>
  )
}
