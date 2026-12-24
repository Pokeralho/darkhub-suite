// Sensor history, alert rules and CSV rows. Pure: no Electron, no I/O.
import { pickPrimaryGpu } from '../../hal/models/gpuMatch.js'

/** The readings kept as history. `unit` also tells the screen how to format them. */
export const METRICS = [
  { id: 'cpuTemp', unit: '°C' }, { id: 'gpuTemp', unit: '°C' }, { id: 'gpuHotspot', unit: '°C' }, { id: 'diskTemp', unit: '°C' },
  { id: 'cpuLoad', unit: '%' }, { id: 'gpuLoad', unit: '%' }, { id: 'ramUsed', unit: '%' }, { id: 'diskActivity', unit: '%' },
  { id: 'cpuClock', unit: 'MHz' }, { id: 'gpuClock', unit: 'MHz' }, { id: 'cpuPower', unit: 'W' }, { id: 'gpuPower', unit: 'W' },
  { id: 'netDown', unit: 'B/s' }, { id: 'netUp', unit: 'B/s' }
]

const val = (x) => {
  const v = x && typeof x === 'object' && 'value' in x ? x.value : x
  return v == null || v === '' || !Number.isFinite(Number(v)) ? null : Number(v)
}
const maxOf = (list) => { const v = list.filter((x) => x != null); return v.length ? Math.max(...v) : null }

/** HardwareService snapshot → { metricId: number | null }. Not read = null, never 0. */
export function readMetrics(snap) {
  const temps = snap?.temps?.values
  const gpu = pickPrimaryGpu(snap?.gpu?.values?.gpus)
  return {
    cpuTemp: val(temps?.main),
    gpuTemp: val(gpu?.temperature),
    gpuHotspot: val(gpu?.hotspot),
    diskTemp: maxOf((temps?.probes || []).filter((p) => p.category === 'storage').map((p) => val(p.temperature))),
    cpuLoad: val(snap?.cpu?.values?.currentLoad),
    gpuLoad: val(gpu?.utilization),
    ramUsed: val(snap?.ram?.values?.percent),
    diskActivity: val(snap?.diskIo?.values?.activity),
    cpuClock: maxOf((temps?.cpuClocks || []).map((c) => val(c.mhz))),
    gpuClock: val(gpu?.clockCore),
    cpuPower: val(temps?.cpuPowerW),
    gpuPower: val(gpu?.powerDraw),
    netDown: val(snap?.network?.values?.rxBps),
    netUp: val(snap?.network?.values?.txBps)
  }
}

/** Fixed-size history of samples, oldest first. */
export class SensorHistory {
  constructor(limit = 3600) { this.limit = limit; this.rows = [] }

  push(at, metrics) {
    this.rows.push({ at, ...metrics })
    if (this.rows.length > this.limit) this.rows.splice(0, this.rows.length - this.limit)
  }

  /**
   * Series for the last `minutes`, in at most `points` time buckets. Each bucket keeps min, average and max, so a short
   * spike is never averaged away; a bucket without samples is a gap (null), not a straight line over it.
   */
  series({ minutes = 5, points = 240, now = Date.now() } = {}) {
    const from = now - minutes * 60000
    const step = Math.max(1000, (minutes * 60000) / points)
    const n = Math.ceil((minutes * 60000) / step)
    const buckets = Array.from({ length: n }, () => null)
    for (const r of this.rows) {
      if (r.at < from || r.at > now) continue
      const i = Math.min(n - 1, Math.floor((r.at - from) / step))
      ;(buckets[i] ||= []).push(r)
    }
    const out = {}
    for (const { id, unit } of METRICS) {
      const all = []
      const data = buckets.map((b) => {
        const v = b ? b.map((r) => r[id]).filter((x) => x != null) : []
        if (!v.length) return null
        all.push(...v)
        return { min: Math.min(...v), avg: v.reduce((a, x) => a + x, 0) / v.length, max: Math.max(...v) }
      })
      out[id] = { unit, data, last: this.rows.length ? this.rows[this.rows.length - 1][id] : null, stats: all.length ? { min: all.reduce((a, x) => Math.min(a, x)), max: all.reduce((a, x) => Math.max(a, x)), avg: all.reduce((a, x) => a + x, 0) / all.length } : null }
    }
    return { from, step, points: n, metrics: out }
  }
}

export const DEFAULT_ALERTS = { enabled: false, limits: { cpuTemp: 90, gpuTemp: 85, diskTemp: 65 } }
const LIMIT_RANGE = { cpuTemp: [50, 110], gpuTemp: [50, 110], diskTemp: [35, 90] }

/** Settings from the renderer or the disk → a valid config. A null limit turns that one alert off. */
export function normalizeAlerts(raw) {
  const limits = {}
  for (const [id, [lo, hi]] of Object.entries(LIMIT_RANGE)) {
    const v = raw?.limits && id in raw.limits ? raw.limits[id] : DEFAULT_ALERTS.limits[id]
    limits[id] = v == null || v === '' ? null : Number.isFinite(Number(v)) ? Math.min(hi, Math.max(lo, Math.round(Number(v)))) : DEFAULT_ALERTS.limits[id]
  }
  return { enabled: raw?.enabled === true, limits }
}

const HOLD_MS = 10000
const REARM_BELOW = 5
const REPEAT_MS = 10 * 60000

/**
 * Fires once when a temperature stays at or over its limit for 10 s (a single hot sample is normal boost behaviour),
 * and again only after it fell 5 °C below the limit, or every 10 minutes while it stays hot.
 */
export class AlertWatcher {
  constructor() { this.state = {} }

  check(at, metrics, config) {
    if (!config?.enabled) { this.state = {}; return [] }
    const fired = []
    for (const [id, limit] of Object.entries(config.limits)) {
      const v = metrics[id]
      const s = (this.state[id] ||= { since: null, firedAt: null })
      if (limit == null || v == null) { s.since = null; continue }
      if (v < limit) {
        s.since = null
        if (v <= limit - REARM_BELOW) s.firedAt = null
        continue
      }
      s.since ??= at
      if (at - s.since < HOLD_MS || (s.firedAt != null && at - s.firedAt < REPEAT_MS)) continue
      s.firedAt = at
      fired.push({ id, value: v, limit })
    }
    return fired
  }
}

/**
 * CSV of the main metrics plus every advanced sensor. The columns are fixed when the recording starts. Excel reads
 * `;` and a decimal comma in Portuguese and `,` with a decimal point in English, so the file follows the app language.
 */
export function csvLayout(snap, lang = 'pt-BR') {
  const comma = String(lang).startsWith('pt')
  const sep = comma ? ';' : ','
  const q = (s) => `"${String(s).replace(/"/g, '""')}"`
  const num = (v) => (v == null ? '' : (comma ? String(Math.round(v * 1000) / 1000).replace('.', ',') : String(Math.round(v * 1000) / 1000)))
  const flat = (s) => {
    const rows = new Map()
    for (const hw of s?.temps?.values?.lhm?.tree || []) for (const x of hw.sensors) {
      let key = `${hw.name} | ${x.type} | ${x.name}`
      for (let n = 2; rows.has(key); n++) key = `${hw.name} | ${x.type} | ${x.name} (${n})`
      rows.set(key, x.value)
    }
    return rows
  }
  const extra = [...flat(snap).keys()]
  return {
    header: [q('time'), ...METRICS.map((m) => q(`${m.id} (${m.unit})`)), ...extra.map(q)].join(sep) + '\r\n',
    row(at, metrics, s) {
      const d = new Date(at)
      const p = (x) => String(x).padStart(2, '0')
      const time = `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`
      const now = flat(s)
      return [q(time), ...METRICS.map((m) => num(metrics[m.id])), ...extra.map((k) => num(now.get(k) ?? null))].join(sep) + '\r\n'
    }
  }
}
