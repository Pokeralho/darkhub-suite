import { ipcMain } from 'electron';
import Logger from './LoggerService.js';
import HAL from '../hal/HardwareHAL.js';

const EMIT_INTERVAL_MS = 1000;

const IDLE_TEARDOWN_MS = 60000;
class HardwareService {
  constructor() {
    this.mainWindow = null;
    this.timer = null;

    this.activeConsumers = 0;
    this._paused = false;
    this._daemonsUp = false;
    this._idleTimer = null;
    this._handlersRegistered = false;
    this._boundWindow = null;
    this._windowListeners = null;
    this._lastSentRefs = {};
    this._listeners = new Set();
    this._holds = new Map();
  }

  /** Called with every sample, once a second while something uses the sensors. */
  onSnapshot(fn) {
    this._listeners.add(fn);
    return () => this._listeners.delete(fn);
  }

  /** The window shows sensors, or a hold asked for samples of its own (alerts, recording). */
  _wantsTicks() {
    return (this.activeConsumers > 0 && !this._paused) || [...this._holds.values()].some((h) => h.tick);
  }

  init(mainWindow) {
    this.mainWindow = mainWindow;
    this._bindWindowVisibility(mainWindow);

    if (this._handlersRegistered) {

      this._lastSentRefs = {};
      return;
    }
    this._handlersRegistered = true;
    Logger.info('HardwareService', 'Motor de telemetria ativado (daemons persistentes, zero spawn por ciclo).');

    // Count consumers per renderer: a reload/crash never sends stopPolling, which
    // used to leave the counter > 0 forever (sensors polled with no listener).
    const perSender = new Map();
    const recompute = () => {
      let total = 0;
      for (const n of perSender.values()) total += n;
      const prev = this.activeConsumers;
      this.activeConsumers = total;
      if (prev === 0 && total > 0) this.start();
      else if (prev > 0 && total === 0) this.stop();
    };
    const dropSender = (id) => {
      if (perSender.delete(id)) recompute();
    };

    const hookedSenders = new Set();
    ipcMain.handle('hardware:startPolling', (event) => {
      const sender = event?.sender;
      const id = sender?.id ?? 0;
      if (!hookedSenders.has(id) && sender?.on) {
        hookedSenders.add(id);
        sender.once('destroyed', () => {
          hookedSenders.delete(id);
          dropSender(id);
        });
        sender.on('render-process-gone', () => dropSender(id));
        // Full main-frame navigation (reload) — not fired for in-page routing.
        sender.on('did-navigate', () => dropSender(id));
      }
      perSender.set(id, (perSender.get(id) || 0) + 1);
      recompute();
      return { ok: true, activeConsumers: this.activeConsumers };
    });

    ipcMain.handle('hardware:stopPolling', (event) => {
      const id = event?.sender?.id ?? 0;
      const n = (perSender.get(id) || 0) - 1;
      if (n > 0) perSender.set(id, n);
      else perSender.delete(id);
      recompute();
      return { ok: true, activeConsumers: this.activeConsumers };
    });
  }

  _bindWindowVisibility(win) {
    if (!win || win === this._boundWindow) return;

    if (this._boundWindow && this._windowListeners && !this._boundWindow.isDestroyed()) {
      for (const [event, handler] of this._windowListeners) {
        this._boundWindow.removeListener(event, handler);
      }
    }

    const pause = () => this._setPaused(true);
    const resume = () => this._setPaused(false);
    const listeners = [
      ['minimize', pause],
      ['hide', pause],
      ['restore', resume],
      ['show', resume]
    ];
    for (const [event, handler] of listeners) win.on(event, handler);

    this._boundWindow = win;
    this._windowListeners = listeners;
  }

  _setPaused(paused) {
    if (this._paused === paused) return;
    this._paused = paused;

    if (paused) {

      if (!this._wantsTicks()) this._stopTimer();
      this._clearIdleTimer();

      this._idleTimer = setTimeout(() => {
        this._idleTimer = null;
        // the game overlay keeps the sensors alive while DarkHub is hidden
        if (!this._paused || this._holds.size) return;
        Logger.info('HardwareService', 'Janela oculta há um tempo — encerrando daemons de sensores.');
        this._stopDaemons();
      }, IDLE_TEARDOWN_MS);
      return;
    }

    this._clearIdleTimer();
    if (this.activeConsumers > 0) this._setup();
  }

  _clearIdleTimer() {
    if (this._idleTimer) {
      clearTimeout(this._idleTimer);
      this._idleTimer = null;
    }
  }

  emitSnapshot() {
    const snapshot = HAL.getSnapshot();
    for (const fn of this._listeners) {
      try { fn(snapshot); } catch (err) { Logger.warn('HardwareService', 'Falha em um consumidor de sensores', err?.message ?? String(err)); }
    }
    if (this.activeConsumers === 0 || this._paused || !this.mainWindow || this.mainWindow.isDestroyed()) return;

    const diff = {};
    let hasChanges = false;
    for (const key of Object.keys(snapshot)) {
      if (this._lastSentRefs[key] !== snapshot[key]) {
        diff[key] = snapshot[key];
        this._lastSentRefs[key] = snapshot[key];
        hasChanges = true;
      }
    }

    if (hasChanges) {
      this.mainWindow.webContents.send('hardware:update', diff);
    }
  }

  _setup() {
    if (!this._daemonsUp) {
      HAL.init();
      this._daemonsUp = true;
    }
    this._stopTimer();

    this.emitSnapshot();
    this.timer = setInterval(() => this.emitSnapshot(), EMIT_INTERVAL_MS);
  }

  _stopTimer() {
    if (this.timer) {
      clearInterval(this.timer);
      this.timer = null;
    }
  }

  _stopDaemons() {
    if (!this._daemonsUp) return;
    HAL.shutdown();
    this._daemonsUp = false;
  }

  start() {
    this._clearIdleTimer();
    if (this._paused) {
      return;
    }
    Logger.info('HardwareService', 'Iniciando telemetria de hardware...');
    this._setup();
  }

  stop() {
    Logger.info('HardwareService', 'Pausando telemetria de hardware (sensores permanecem vivos por 60s)...');
    if (!this._wantsTicks()) this._stopTimer();
    this._lastSentRefs = {};
    this._clearIdleTimer();
    this._idleTimer = setTimeout(() => {
      this._idleTimer = null;
      if ((this.activeConsumers === 0 || this._paused) && !this._holds.size) {
        Logger.info('HardwareService', 'Nenhum consumidor de telemetria ativo por 60s — encerrando daemons de sensores.');
        this._stopDaemons();
      }
    }, IDLE_TEARDOWN_MS);
  }

  /**
   * Keeps the sensor daemons running for a main-process consumer (the game overlay), even with the window hidden.
   * tick: also keep the once-a-second samples going (onSnapshot).
   */
  holdSensors(tag, { tick = false } = {}) {
    this._holds.set(tag, { tick });
    this._clearIdleTimer();
    if (!this._daemonsUp) {
      HAL.init();
      this._daemonsUp = true;
    }
    if (tick && !this.timer) this.timer = setInterval(() => this.emitSnapshot(), EMIT_INTERVAL_MS);
  }

  releaseSensors(tag) {
    if (!this._holds.delete(tag)) return;
    if (!this._wantsTicks()) this._stopTimer();
    if (!this._holds.size && (this.activeConsumers === 0 || this._paused)) this.stop();
  }

  /** Latest readings (same shape the renderer receives). */
  snapshot() {
    return HAL.getSnapshot();
  }

  teardown() {
    this._clearIdleTimer();
    this._stopTimer();
    this._stopDaemons();
    this._lastSentRefs = {};
  }
}

export default new HardwareService();
