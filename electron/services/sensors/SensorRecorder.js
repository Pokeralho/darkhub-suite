import fs from 'node:fs'
import path from 'node:path'
import { AlertWatcher, SensorHistory, csvLayout, normalizeAlerts, readMetrics } from './sensorSeries.js'

const TEXT = {
  'pt-BR': { cpuTemp: 'CPU quente', gpuTemp: 'GPU quente', diskTemp: 'Disco quente', body: (v, l) => `${v} °C, acima do seu limite de ${l} °C há 10 segundos.` },
  'en-US': { cpuTemp: 'Hot CPU', gpuTemp: 'Hot GPU', diskTemp: 'Hot drive', body: (v, l) => `${v} °C, above your limit of ${l} °C for 10 seconds.` }
}
const TAG = 'recorder'

/**
 * Listens to every sensor sample: one hour of history, temperature alerts and recording to CSV. Alerts and a recording
 * keep the sensors running with the window closed to the tray; the history alone does not.
 */
export class SensorRecorder {
  constructor({ hardware, settingsFile, notify, logger, now = Date.now }) {
    Object.assign(this, { hardware, settingsFile, notify, logger, now })
    this.history = new SensorHistory()
    this.watcher = new AlertWatcher()
    this.recording = null
    let saved = {}
    try { saved = JSON.parse(fs.readFileSync(settingsFile, 'utf8')) } catch { /* first run */ }
    this.alerts = normalizeAlerts(saved.alerts)
    this.lang = saved.lang === 'en-US' ? 'en-US' : 'pt-BR'
    hardware.onSnapshot((snap) => this.sample(snap))
    this._hold()
  }

  _hold() {
    if (this.alerts.enabled || this.recording) this.hardware.holdSensors(TAG, { tick: true })
    else this.hardware.releaseSensors(TAG)
  }

  sample(snap) {
    const at = this.now()
    const metrics = readMetrics(snap)
    this.history.push(at, metrics)
    for (const a of this.watcher.check(at, metrics, this.alerts)) {
      const text = TEXT[this.lang]
      try { this.notify(`DarkHub: ${text[a.id]}`, text.body(Math.round(a.value), a.limit)) } catch (e) { this.logger?.warn?.('Sensors', `alert: ${e.message}`) }
    }
    const rec = this.recording
    if (!rec) return
    // the advanced sensors need a few seconds to answer: starting without them would leave their columns out
    if (!rec.layout) {
      if (!snap?.temps?.values?.lhm && at - rec.startedAt < 8000) return
      rec.layout = csvLayout(snap, this.lang)
      rec.stream.write('\uFEFF' + rec.layout.header)
    }
    rec.stream.write(rec.layout.row(at, metrics, snap))
    rec.rows++
  }

  status() {
    const r = this.recording
    return { ok: true, alerts: this.alerts, recording: r ? { file: r.file, rows: r.rows, startedAt: r.startedAt } : null, lastFile: this.lastFile ?? null, error: this.lastError ?? null }
  }

  setAlerts(raw, lang) {
    this.alerts = normalizeAlerts(raw)
    if (lang === 'pt-BR' || lang === 'en-US') this.lang = lang
    fs.mkdirSync(path.dirname(this.settingsFile), { recursive: true })
    fs.writeFileSync(this.settingsFile, JSON.stringify({ alerts: this.alerts, lang: this.lang }))
    this._hold()
    return this.status()
  }

  startRecording(file, lang) {
    if (this.recording) return this.status()
    if (lang === 'pt-BR' || lang === 'en-US') this.lang = lang
    this.lastError = null
    const stream = fs.createWriteStream(file, { flags: 'w' })
    stream.on('error', (e) => {
      // disk full, drive removed: the recording ends and the screen says so
      this.lastError = e.message
      this.logger?.warn?.('Sensors', `recording: ${e.message}`)
      if (this.recording?.stream === stream) { this.recording = null; this._hold() }
    })
    this.recording = { file, stream, rows: 0, startedAt: this.now(), layout: null }
    this._hold()
    return this.status()
  }

  async stopRecording() {
    const r = this.recording
    if (!r) return this.status()
    this.recording = null
    this._hold()
    await new Promise((resolve) => { r.stream.end(resolve); r.stream.once('error', resolve) })
    this.lastFile = r.file
    return this.status()
  }
}
