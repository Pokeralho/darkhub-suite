// Statistics of a GPU stress run, from the test window's frame-time histogram (0.05 ms buckets) and the per-second
// sensor samples taken by DarkHub while it ran.
export const HIST_RES = 20

/** Frame-time percentile (ms) from sparse [bucket, count] pairs. */
export function percentileFt(hist, p) {
  const pairs = (Array.isArray(hist) ? hist : []).filter((x) => Array.isArray(x) && x[1] > 0).sort((a, b) => a[0] - b[0])
  const total = pairs.reduce((n, [, c]) => n + c, 0)
  if (!total) return null
  const rank = Math.ceil((p / 100) * total)
  let seen = 0
  for (const [bucket, count] of pairs) {
    seen += count
    if (seen >= rank) return bucket / HIST_RES
  }
  return pairs[pairs.length - 1][0] / HIST_RES
}

const fpsOf = (ms) => (ms && ms > 0 ? 1000 / ms : null)
const round = (v, d = 1) => (v == null || !Number.isFinite(v) ? null : Math.round(v * 10 ** d) / 10 ** d)

export function frameStats(done) {
  const frames = Number(done?.frames) || 0
  const elapsedMs = Number(done?.elapsedMs) || 0
  return {
    score: frames,
    avgFps: round(elapsedMs > 0 ? (frames * 1000) / elapsedMs : null),
    // "1% low": the FPS of the 99th-percentile frame time (the slowest 1% of frames)
    low1Fps: round(fpsOf(percentileFt(done?.hist, 99))),
    minFps: round(fpsOf(done?.maxFt)),
    maxFps: round(fpsOf(done?.minFt))
  }
}

export function sensorStats(samples) {
  const vals = (k) => samples.map((s) => s[k]).filter((v) => v != null && Number.isFinite(v))
  const max = (k) => { const v = vals(k); return v.length ? Math.max(...v) : null }
  const avg = (k) => { const v = vals(k); return v.length ? round(v.reduce((a, b) => a + b, 0) / v.length) : null }
  return { maxTempC: max('tempC'), maxHotspotC: max('hotspotC'), avgPowerW: avg('powerW'), maxPowerW: max('powerW'), avgClockMhz: avg('clockMhz'), avgUtil: avg('util') }
}

const CSV_COLS = ['elapsed_s', 'fps', 'frames', 'artifacts', 'vram_gbps', 'vram_errors', 'gpu_util_pct', 'gpu_temp_c', 'gpu_hotspot_c', 'gpu_power_w', 'gpu_clock_mhz', 'vram_used_mb']
const cell = (v) => (v == null || (typeof v === 'number' && !Number.isFinite(v)) ? '' : typeof v === 'number' ? String(round(v, 2)) : String(v))

export function toCsv(samples) {
  const rows = samples.map((s) => [s.elapsedS, s.fps, s.frames, s.artifacts, s.gbps, s.errors, s.util, s.tempC, s.hotspotC, s.powerW, s.clockMhz, s.vramUsedMb].map(cell).join(','))
  return `${CSV_COLS.join(',')}\n${rows.join('\n')}\n`
}

/**
 * GPU readings for the stress run from a HAL snapshot: the adapter with the most VRAM (the one under test on a
 * hybrid laptop) and, when advanced sensors run, its LibreHardwareMonitor hot spot, power and core clock.
 */
export function pickGpuSample(snapshot) {
  const gpus = snapshot?.gpu?.values?.gpus || []
  const v = (s) => (s && s.value != null && Number.isFinite(Number(s.value)) ? Number(s.value) : null)
  const gpu = [...gpus].sort((a, b) => (v(b.vramTotal) || 0) - (v(a.vramTotal) || 0))[0]
  const probe = (snapshot?.temps?.values?.probes || []).find((p) => p.category === 'gpu' && (!gpu || !p.name || String(p.name).includes(gpu.name) || String(gpu.name).includes(p.name)))
    || (snapshot?.temps?.values?.probes || []).find((p) => p.category === 'gpu')
  const tree = snapshot?.temps?.values?.lhm?.tree || []
  const hw = tree.find((h) => /^Gpu/.test(h.kind) && (!gpu || h.name === gpu.name || String(h.name).includes(gpu.name) || String(gpu.name).includes(h.name)))
    || tree.find((h) => /^Gpu/.test(h.kind))
  const lhm = (type, re) => { const s = hw?.sensors?.find((x) => x.type === type && re.test(x.name)); return s ? s.value : null }
  return {
    name: gpu?.name || hw?.name || null,
    util: v(gpu?.utilization) ?? lhm('Load', /^GPU Core$/),
    vramUsedMb: v(gpu?.vramUsed),
    tempC: v(probe?.temperature) ?? lhm('Temperature', /^GPU Core$/),
    hotspotC: lhm('Temperature', /Hot ?Spot/i),
    powerW: lhm('Power', /^(GPU Package|GPU Power|GPU Core)$/),
    clockMhz: lhm('Clock', /^GPU Core$/)
  }
}
