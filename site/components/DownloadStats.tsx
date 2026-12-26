'use client'

import { useEffect, useState, type ReactNode } from 'react'

interface Row {
  day: string
  kind: 'install' | 'update' | 'direct'
  version: string
  platform: string
  country: string
  count: number
}
interface Group { name: string; total: number; installs: number; updates: number; direct: number }
const filters = ['version', 'country', 'platform'] as const
type Filter = typeof filters[number]
const noFilter: Record<Filter, string> = { version: '', country: '', platform: '' }

const numberFmt = new Intl.NumberFormat('en-US')
const formatCount = (value: number) => numberFmt.format(value)
const platformLabels: Record<string, string> = {
  'linux-x86_64': 'Linux (x86_64)',
  'macos-aarch64': 'macOS (Apple Silicon)',
  'windows-x86_64': 'Windows (x64)',
}
const regionNames = new Intl.DisplayNames(['en'], { type: 'region' })
function countryLabel(code: string) {
  if (!code || code === 'XX') return 'Unknown'
  try { return regionNames.of(code) ?? code } catch { return code }
}

const platformLabel = (platform: string) => platformLabels[platform] ?? platform
const newestFirst = (a: string, b: string) => b.localeCompare(a, 'en', { numeric: true })
const parts = ({ installs, updates, direct }: Group) => [
  installs && `${formatCount(installs)} ${installs === 1 ? 'install' : 'installs'}`,
  updates && `${formatCount(updates)} ${updates === 1 ? 'update' : 'updates'}`,
  direct && `${formatCount(direct)} direct`,
].filter(Boolean).join(' · ')

function groupBy(rows: Row[], key: 'day' | Filter) {
  const groups = new Map<string, Group>()
  for (const row of rows) {
    const group = groups.get(row[key]) ?? { name: row[key], total: 0, installs: 0, updates: 0, direct: 0 }
    group.total += row.count
    group[row.kind === 'install' ? 'installs' : row.kind === 'update' ? 'updates' : 'direct'] += row.count
    groups.set(row[key], group)
  }
  return [...groups.values()].sort((a, b) => b.total - a.total || a.name.localeCompare(b.name))
}

function DailyChart({ days }: { days: Group[] }) {
  const count = days.length
  if (!count) return null
  const max = Math.max(1, ...days.map(day => day.total))
  const chartW = 600
  const chartH = 120
  const gap = 4
  const width = Math.min(36, Math.max(6, Math.floor((chartW - gap * (count - 1)) / count)))
  const start = Math.max(0, Math.floor((chartW - width * count - gap * (count - 1)) / 2))
  return <section className="stats-section">
    <h2>Recent activity</h2>
    <p className="stats-note">Downloads a day, in UTC. Days without any are left out.</p>
    <div className="stats-chart-wrap">
      <svg className="stats-chart" viewBox="0 0 600 120" role="img"
        aria-label={`Daily downloads chart across ${count} ${count === 1 ? 'day' : 'days'}, peaking at ${max} downloads in a day`}>
        {days.map((day, index) => {
          const height = Math.max(3, Math.round((day.total / max) * (chartH - 12)))
          return <rect key={day.name} className="stats-chart-bar" x={start + index * (width + gap)}
            y={chartH - height} width={width} height={height} rx="2">
            <title>{`${day.name}: ${formatCount(day.total)} (${parts(day)})`}</title>
          </rect>
        })}
      </svg>
      <div className="stats-chart-axis">
        <span>{days[0].name}</span>
        <span>Peak: {formatCount(max)}/day</span>
        <span>{days.at(-1)!.name}</span>
      </div>
    </div>
  </section>
}

function Breakdown({ title, rows, label }: { title: string; rows: Group[]; label: (name: string) => ReactNode }) {
  const max = Math.max(1, ...rows.map(row => row.total))
  return <section className="stats-section">
    <h2>{title}</h2>
    <ul className="stats-list">
      {rows.map(row => {
        const width = Math.max(4, Math.round(row.total / max * 100))
        return <li key={row.name} className="stats-row">
          <div className="stats-row-head">
            <span className="stats-row-name">{label(row.name)}</span>
            <span className="stats-row-meta">
              <strong>{formatCount(row.total)}</strong>{' '}
              <span className="stats-row-sub">({parts(row)})</span>
            </span>
          </div>
          <svg className="stats-bar" viewBox="0 0 100 6" preserveAspectRatio="none" aria-hidden="true">
            <rect className="stats-bar-track" x="0" y="0" width="100" height="6" />
            <rect className="stats-bar-fill" x="0" y="0" width={width} height="6" />
          </svg>
        </li>
      })}
    </ul>
  </section>
}

export function DownloadStats() {
  const [rows, setRows] = useState<Row[]>()
  const [failed, setFailed] = useState(false)
  const [chosen, setChosen] = useState(noFilter)

  useEffect(() => {
    const abort = new AbortController()
    fetch('/api/stats', { signal: abort.signal }).then(async response => {
      if (!response.ok) throw new Error('Download counts are unavailable')
      setRows((await response.json()).rows)
    }).catch(() => { if (!abort.signal.aborted) setFailed(true) })
    return () => abort.abort()
  }, [])

  if (failed) return <div className="stats-empty" role="status">The counts could not be read. Reload the page to sign in again.</div>
  if (!rows) return <div className="stats-empty" role="status">Loading downloads…</div>

  const labels: Record<Filter, (name: string) => string> = {
    version: name => `v${name}`, country: countryLabel, platform: platformLabel,
  }
  const names = (key: Filter) => [...new Set(rows.map(row => row[key]))]
    .sort(key === 'version' ? newestFirst : (a, b) => labels[key](a).localeCompare(labels[key](b)))
  const shown = rows.filter(row => filters.every(key => !chosen[key] || row[key] === chosen[key]))
  const sum = (kind?: Row['kind']) => shown.reduce((total, row) => total + (!kind || row.kind === kind ? row.count : 0), 0)
  const totals: [string, number][] = [
    ['All downloads', sum()], ['Installs', sum('install')], ['Updates', sum('update')], ['Direct', sum('direct')],
  ]
  return <>
    <div className="stats-filters">
      {([['version', 'Version', 'All versions'], ['country', 'Country', 'All countries'], ['platform', 'Platform', 'All platforms']] as const)
        .map(([key, title, all]) => <label key={key}>
          {title}
          <select value={chosen[key]} onChange={event => setChosen({ ...chosen, [key]: event.target.value })}>
            <option value="">{all}</option>
            {names(key).map(name => <option key={name} value={name}>{labels[key](name)}</option>)}
          </select>
        </label>)}
    </div>
    {filters.some(key => chosen[key]) &&
      <button type="button" className="stats-clear" onClick={() => setChosen(noFilter)}>Clear filters</button>}
    {shown.length === 0 ? <div className="stats-empty" role="status">No downloads match these filters.</div> : <>
      <section className="stats-summary" aria-label="Totals">
        {totals.map(([label, value]) => <div key={label} className="stats-card">
          <span className="stats-card-label">{label}</span>
          <strong className="stats-card-value">{formatCount(value)}</strong>
        </div>)}
      </section>
      <DailyChart days={groupBy(shown, 'day').sort((a, b) => a.name.localeCompare(b.name)).slice(-30)} />
      <Breakdown title="By release" rows={groupBy(shown, 'version').sort((a, b) => newestFirst(a.name, b.name))}
        label={name => <code>v{name}</code>} />
      <Breakdown title="By country" rows={groupBy(shown, 'country')}
        label={name => <>{countryLabel(name)} <code className="stats-code">{name}</code></>} />
      <Breakdown title="By platform" rows={groupBy(shown, 'platform')} label={platformLabel} />
    </>}
    <section className="stats-section stats-foot">
      <h2>What is counted</h2>
      <p className="stats-note">
        An install is a download by the install command, an update is one by zerohead itself, and a direct download is one with a browser. They are downloads, not people: installing twice counts twice, and your own computers are in here too. Release checks, scripts and link crawlers are left out. Counts before 14 December 2026 were not checked for them.
      </p>
    </section>
  </>
}
