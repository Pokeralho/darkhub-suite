// @vitest-environment node
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { EventEmitter } from 'node:events'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'

vi.mock('electron', () => ({ default: {}, app: { getPath: () => os.tmpdir(), isPackaged: false }, ipcMain: { handle: () => {} } }))
vi.mock('systeminformation', () => ({ default: { graphics: async () => ({ controllers: [] }) } }))

// @ts-ignore plain JS modules
import SensorBus from '../electron/hal/collectors/SensorBus.js'
// @ts-ignore
import NvidiaDaemon from '../electron/hal/collectors/NvidiaDaemon.js'
// @ts-ignore
import GpuCollector from '../electron/hal/collectors/GpuCollector.js'
// @ts-ignore
import TempsCollector from '../electron/hal/collectors/TempsCollector.js'
// @ts-ignore
import lhmState from '../electron/hal/collectors/lhmState.js'
// @ts-ignore
import { silenceWatchdog } from '../electron/hal/collectors/silenceWatchdog.js'
// @ts-ignore
import { AlertWatcher, SensorHistory, csvLayout, normalizeAlerts, readMetrics } from '../electron/services/sensors/sensorSeries.js'
// @ts-ignore
import { SensorRecorder } from '../electron/services/sensors/SensorRecorder.js'

const lhm = (hw: any[], extra = {}) => SensorBus.emit('data', { type: 'lhm', pawnio: true, admin: true, hw, ...extra })
const radeon = { kind: 'GpuAmd', name: 'AMD Radeon RX 7800 XT', s: [['Temperature', 'GPU Core', 61], ['Temperature', 'GPU Hot Spot', 74], ['Clock', 'GPU Core', 2400], ['Clock', 'GPU Memory', 2425], ['Power', 'GPU Package', 210], ['Fan', 'GPU Fan', 1500], ['Control', 'GPU Fan', 42], ['Load', 'GPU Core', 97]] }

let clock = 1_800_000_000_000
beforeEach(() => { clock += 3600_000; vi.useFakeTimers({ now: clock }) })
afterEach(() => { vi.useRealTimers() })

describe('GPU readings', () => {
  it('an AMD card gets temperature, clocks, power and fan from the advanced sensors', () => {
    SensorBus.emit('data', { type: 'gpu', adapters: [{ name: 'AMD Radeon RX 7800 XT', utilization: 90, memoryUsed: 8000, memoryTotal: 16368 }] })
    lhm([radeon])
    const g = GpuCollector.poll().values.gpus[0]
    expect([g.temperature.value, g.hotspot.value, g.clockCore.value, g.powerDraw.value, g.fanSpeed.value, g.fanRpm.value]).toEqual([61, 74, 2400, 210, 42, 1500])
    expect(g.vramTotal.value).toBe(16368)
  })

  it('NVIDIA falls back to nvidia-smi when the advanced sensors stop', () => {
    SensorBus.emit('data', { type: 'gpu', adapters: [{ name: 'NVIDIA GeForce RTX 5060', utilization: 5, memoryUsed: 1, memoryTotal: 8151 }] })
    NvidiaDaemon.emit('data', { type: 'nvidia', gpus: [{ index: 0, name: 'NVIDIA GeForce RTX 5060', temperature: 50, utilization: 4 }] })
    lhm([{ kind: 'GpuNvidia', name: 'NVIDIA GeForce RTX 5060', s: [['Temperature', 'GPU Core', 47.1]] }])
    expect(GpuCollector.poll().values.gpus[0].temperature).toMatchObject({ value: 47.1, source: 'lhm' })
    vi.advanceTimersByTime(12000)
    expect(GpuCollector.poll().values.gpus[0].temperature).toMatchObject({ value: 50, source: 'nvidia-smi' })
    expect(TempsCollector.poll().values.lhm).toBeNull()
  })
})

describe('temperatures', () => {
  it('drive temperatures come from the live sensor, Windows only fills in the drives it misses', () => {
    SensorBus.emit('data', { type: 'diskTemps', drives: [{ model: 'Samsung SSD 980', busType: 'NVMe', tempC: 30 }, { model: 'WDC WD10', mediaType: 'HDD', tempC: 33 }] })
    lhm([{ kind: 'Storage', name: 'Samsung SSD 980 1TB', s: [['Temperature', 'Temperature', 52]] }])
    const disks = TempsCollector.poll().values.probes.filter((p: any) => p.category === 'storage').map((p: any) => [p.name, p.temperature.value])
    expect(disks).toEqual([['Samsung SSD 980 1TB', 52], ['WDC WD10 (HDD)', 33]])
  })

  it('reads hybrid Intel cores and ignores the effective clock of a sleeping core', () => {
    lhm([{ kind: 'Cpu', name: 'Intel Core i7-14700K', s: [['Temperature', 'CPU Package', 60], ['Temperature', 'P-Core #1', 58], ['Temperature', 'E-Core #2', 49], ['Clock', 'P-Core #1', 5400], ['Clock', 'P-Core #1 (Effective)', 12]] }])
    const v = TempsCollector.poll().values
    expect(v.cpuCores.map((c: any) => c.name)).toEqual(['P-Core #1', 'E-Core #2'])
    expect(v.cpuClocks).toEqual([{ name: 'P-Core #1', mhz: 5400 }])
  })

  it('min and max can be reset, and repeated sensor names do not share a range', () => {
    const copy = (a: number, b: number) => lhm([{ kind: 'GpuNvidia', name: 'X', s: [['Load', 'D3D Copy', a], ['Load', 'D3D Copy', b]] }])
    copy(1, 90); copy(5, 80)
    expect(lhmState.summary.tree[0].sensors.map((s: any) => [s.min, s.max])).toEqual([[1, 5], [80, 90]])
    lhmState.resetMinMax()
    expect(lhmState.summary.tree[0].sensors.map((s: any) => [s.min, s.max])).toEqual([[5, 5], [80, 80]])
  })
})

describe('silent helper', () => {
  const child = () => Object.assign(new EventEmitter(), { kill: vi.fn() })
  it('is killed when it stops reporting, not while it reports', () => {
    const c = child()
    const alive = silenceWatchdog(c, 20000)
    for (let i = 0; i < 10; i++) { vi.advanceTimersByTime(5000); alive() }
    expect(c.kill).not.toHaveBeenCalled()
    vi.advanceTimersByTime(30000)
    expect(c.kill).toHaveBeenCalledTimes(1)
  })
  it('waking the PC from sleep is not silence', () => {
    const c = child()
    silenceWatchdog(c, 20000)
    vi.setSystemTime(Date.now() + 3600_000)
    vi.advanceTimersByTime(5000)
    expect(c.kill).not.toHaveBeenCalled()
  })
})

describe('history', () => {
  it('keeps the spike and leaves a gap where nothing was read', () => {
    const h = new SensorHistory()
    const now = Date.now()
    for (let i = 300; i > 0; i--) if (i < 100 || i > 200) h.push(now - i * 1000, { cpuTemp: i === 50 ? 99 : 60 })
    const s = h.series({ minutes: 5, points: 60, now }).metrics.cpuTemp
    expect(s.stats).toMatchObject({ min: 60, max: 99 })
    expect(Math.max(...s.data.filter(Boolean).map((d: any) => d.max))).toBe(99)
    expect(s.data.slice(22, 38).every((d: any) => d === null)).toBe(true)
    expect(h.series({ minutes: 5, now }).metrics.gpuTemp.stats).toBeNull()
  })
  it('an unread sensor is null, never 0', () => {
    expect(readMetrics({ gpu: { values: { gpus: [{ name: 'RTX', temperature: { value: null } }] } } })).toMatchObject({ gpuTemp: null, cpuTemp: null, diskTemp: null })
  })
})

describe('temperature alerts', () => {
  const cfg = normalizeAlerts({ enabled: true, limits: { cpuTemp: 90, gpuTemp: null } })
  it('needs 10 s over the limit, fires once, and re-arms after cooling down', () => {
    const w = new AlertWatcher()
    const run = (temps: number[], from: number) => temps.flatMap((v, i) => w.check((from + i) * 1000, { cpuTemp: v, gpuTemp: 200 }, cfg))
    expect(run(Array(9).fill(95), 0)).toEqual([])
    expect(run([80, ...Array(9).fill(95)], 9)).toEqual([]) // interrupted
    expect(run(Array(60).fill(95), 100)).toEqual([{ id: 'cpuTemp', value: 95, limit: 90 }])
    expect(run([88, ...Array(20).fill(95)], 200)).toEqual([]) // 88 is not cool enough to warn again
    expect(run([80, ...Array(20).fill(95)], 300)).toHaveLength(1)
  })
  it('limits are clamped and an old or broken file is safe', () => {
    expect(normalizeAlerts({ enabled: true, limits: { cpuTemp: 5, diskTemp: 'x' } }).limits).toEqual({ cpuTemp: 50, gpuTemp: 85, diskTemp: 65 })
    expect(normalizeAlerts(null).enabled).toBe(false)
  })
})

describe('recorder', () => {
  const snap = (v: number) => ({ cpu: { values: { currentLoad: { value: v } } }, temps: { values: { lhm: { tree: [{ name: 'Chip "A"', sensors: [{ type: 'Fan', name: 'Fan', value: 1000.5 }] }] }, probes: [] } } })
  it('writes a CSV that Excel opens in the app language', () => {
    const pt = csvLayout(snap(1), 'pt-BR')
    expect(pt.header).toContain('"cpuLoad (%)";')
    expect(pt.header).toContain('"Chip ""A"" | Fan | Fan"')
    expect(pt.row(0, { cpuLoad: 12.5 }, snap(1))).toMatch(/;12,5;.*;1000,5\r\n$/)
    expect(csvLayout(snap(1), 'en-US').row(0, { cpuLoad: 12.5 }, snap(1))).toMatch(/,12\.5,.*,1000\.5\r\n$/)
  })

  it('holds the sensors only while recording or alerting, and saves the rows', async () => {
    vi.useRealTimers()
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dh-rec-'))
    let feed: any
    const hardware = { onSnapshot: (f: any) => { feed = f }, holdSensors: vi.fn(), releaseSensors: vi.fn() }
    const r = new SensorRecorder({ hardware, settingsFile: path.join(dir, 's.json'), notify: vi.fn() })
    expect(hardware.holdSensors).not.toHaveBeenCalled()
    r.startRecording(path.join(dir, 'a.csv'), 'en-US')
    expect(hardware.holdSensors).toHaveBeenCalledWith('recorder', { tick: true })
    feed(snap(10)); feed(snap(20))
    const st = await r.stopRecording()
    expect(st).toMatchObject({ recording: null, lastFile: path.join(dir, 'a.csv') })
    expect(fs.readFileSync(path.join(dir, 'a.csv'), 'utf8').trim().split('\r\n')).toHaveLength(3)
    r.setAlerts({ enabled: true, limits: { cpuTemp: 80 } }, 'en-US')
    expect(new SensorRecorder({ hardware, settingsFile: path.join(dir, 's.json'), notify: vi.fn() }).alerts).toMatchObject({ enabled: true, limits: { cpuTemp: 80 } })
    fs.rmSync(dir, { recursive: true, force: true })
  })
})
