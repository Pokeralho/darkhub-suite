import { ipcMain } from 'electron';
import Logger from './LoggerService.js';
import HAL from '../hal/HardwareHAL.js';

/** Cadência de emissão para a UI. A amostragem real é feita pelos daemons. */
const EMIT_INTERVAL_MS = 1000;

/**
 * HardwareService — orquestra a telemetria enviada ao renderer.
 *
 * ARQUITETURA ATUAL (zero spawn por ciclo):
 * Os coletores não executam mais processos. Toda a amostragem acontece dentro
 * de daemons persistentes (FastSensorDaemon via PDH, SlowSensorDaemon e
 * NvidiaDaemon) e os coletores apenas formatam o último valor recebido.
 * Consequências:
 *
 *   - Não são necessários múltiplos loops de frequência. Antes existiam três
 *     (`fast` 1s, `medium` 3s, `slow` 10s) porque cada um agrupava chamadas de
 *     custo diferente; hoje um snapshot completo é uma leitura de memória, e a
 *     cadência de cada métrica é definida pelos ticks internos do daemon.
 *   - O único trabalho periódico aqui é montar o diff e emitir o evento IPC.
 *
 * ECONOMIA QUANDO A JANELA NÃO ESTÁ VISÍVEL (minimizada ou na bandeja):
 * A suspensão é feita em dois estágios, porque medimos que os custos são
 * assimétricos — em regime permanente os daemons consomem ~2% de um núcleo,
 * mas subir os dois custa cerca de 10 s de CPU (compilação/carga do wrapper
 * P/Invoke, sondagem de capacidades, inicialização do PowerShell).
 *
 *   1. Imediatamente: para o timer de emissão. Zero IPC e zero trabalho no
 *      renderer, com custo de retomada nulo.
 *   2. Após IDLE_TEARDOWN_MS oculto: encerra também os daemons.
 *
 * Assim, minimizar por alguns segundos não paga o preço do religamento, e
 * deixar o app na bandeja por muito tempo libera tudo.
 */

/** Tempo oculto antes de encerrar os daemons, não apenas pausar a emissão. */
const IDLE_TEARDOWN_MS = 60000;
class HardwareService {
  constructor() {
    this.mainWindow = null;
    this.timer = null;
    /**
     * Consumidores ativos (Dashboard/SystemMonitor montados). O polling só roda
     * enquanto houver ao menos um, evitando telemetria contínua quando o
     * usuário está em outras telas.
     */
    this.activeConsumers = 0;
    this._paused = false;
    this._daemonsUp = false;
    this._idleTimer = null;
    this._handlersRegistered = false;
    this._boundWindow = null;
    this._windowListeners = null;
    this._lastSentRefs = {};
  }

  /**
   * Pode ser chamado mais de uma vez (o main chama no startup e novamente se a
   * janela for recriada a partir da bandeja). Os handlers IPC são registrados
   * apenas na primeira chamada — `ipcMain.handle` lança se o mesmo canal for
   * registrado duas vezes.
   */
  init(mainWindow) {
    this.mainWindow = mainWindow;
    this._bindWindowVisibility(mainWindow);

    if (this._handlersRegistered) {
      // Nova janela: o cache de referências não vale mais, pois o renderer
      // recomeça sem estado e precisa receber o snapshot completo.
      this._lastSentRefs = {};
      return;
    }
    this._handlersRegistered = true;
    Logger.info('HardwareService', 'Motor de telemetria ativado (daemons persistentes, zero spawn por ciclo).');

    ipcMain.handle('hardware:startPolling', () => {
      this.activeConsumers += 1;
      if (this.activeConsumers === 1) this.start();
      return { ok: true, activeConsumers: this.activeConsumers };
    });

    ipcMain.handle('hardware:stopPolling', () => {
      this.activeConsumers = Math.max(0, this.activeConsumers - 1);
      if (this.activeConsumers === 0) this.stop();
      return { ok: true, activeConsumers: this.activeConsumers };
    });
  }

  /** Suspende a coleta quando a janela não está visível para o usuário. */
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
      // Estágio 1: para de emitir agora (barato e reversível na hora).
      this._stopTimer();
      this._clearIdleTimer();
      // Estágio 2: se seguir oculta, derruba os daemons.
      this._idleTimer = setTimeout(() => {
        this._idleTimer = null;
        if (!this._paused) return;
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
    if (!this.mainWindow || this.mainWindow.isDestroyed()) return;

    const snapshot = HAL.getSnapshot();

    // Envia apenas os sensores cuja referência mudou desde a última emissão.
    // Como cada coletor memoiza seu resultado, um sensor só troca de identidade
    // quando o daemon entrega uma amostra nova — então métricas de cadência
    // baixa (processos a 5s, armazenamento a 30s) não são reserializadas nem
    // retransmitidas a cada segundo, e o renderer pode fazer merge parcial sem
    // invalidar memoização por identidade de objeto.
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

  /** Sobe daemons (se necessário) + timer de emissão. */
  _setup() {
    if (!this._daemonsUp) {
      HAL.init();
      this._daemonsUp = true;
    }
    this._stopTimer();
    // Primeira emissão imediata para a UI não abrir vazia esperando 1s.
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
    if (this._paused) {
      // Consumidor apareceu com a janela oculta: nada a fazer agora, o resume
      // cuidará de subir a coleta.
      return;
    }
    Logger.info('HardwareService', 'Iniciando telemetria de hardware...');
    this._setup();
  }

  stop() {
    Logger.info('HardwareService', 'Encerrando telemetria de hardware...');
    this._clearIdleTimer();
    this._stopTimer();
    this._stopDaemons();
    this._lastSentRefs = {};
  }
}

export default new HardwareService();
