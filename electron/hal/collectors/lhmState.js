import SensorBus from './SensorBus.js';
import { summarizeLhm } from './lhmSummary.js';

const FRESH_MS = 10000;

/** Latest advanced-sensors sample, summarized once and shared by the collectors, with session min/max per sensor. */
class LhmState {
  constructor() {
    this.summary = null;
    this.stamp = 0;
    this._minMax = new Map();
    SensorBus.on('data', (payload) => {
      if (payload.type !== 'lhm') return;
      this.summary = summarizeLhm(payload);
      this.stamp = Date.now();
      this._track(this.summary.tree);
    });
  }

  /** The summary, or null while the advanced sensors are off or stopped reporting. */
  fresh() { return this.summary && Date.now() - this.stamp <= FRESH_MS ? this.summary : null; }

  resetMinMax() {
    this._minMax.clear();
    if (this.summary) this._track(this.summary.tree);
  }

  /** Session min/max per sensor, like HWMonitor; written onto the tree entries. */
  _track(tree) {
    for (const hw of tree) {
      const seen = new Map();
      for (const x of hw.sensors) {
        // some components repeat a name (several "D3D Copy" engines): each one keeps its own range
        const base = `${hw.kind}|${hw.name}|${x.type}|${x.name}`;
        const n = seen.get(base) || 0;
        seen.set(base, n + 1);
        const key = `${base}|${n}`;
        const m = this._minMax.get(key) || { min: x.value, max: x.value };
        m.min = Math.min(m.min, x.value);
        m.max = Math.max(m.max, x.value);
        this._minMax.set(key, m);
        x.min = m.min; x.max = m.max;
      }
    }
  }
}

export default new LhmState();
