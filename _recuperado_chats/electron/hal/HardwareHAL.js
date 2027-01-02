import Logger from '../services/LoggerService.js';
import CpuCollector from './collectors/CpuCollector.js';
import RamCollector from './collectors/RamCollector.js';
import GpuCollector from './collectors/GpuCollector.js';
import DiskCollector from './collectors/DiskCollector.js';
import NetworkCollector from './collectors/NetworkCollector.js';
import TempsCollector from './collectors/TempsCollector.js';
import ProcessCollector from './collectors/ProcessCollector.js';
import StorageCollector from './collectors/StorageCollector.js';
import LatencyCollector from './collectors/LatencyCollector.js';
import SensorBus from './collectors/SensorBus.js';
import NvidiaDaemon from './collectors/NvidiaDaemon.js';

/**
 * HardwareHAL — camada de abstração de hardware.
 *
 * Todos os coletores agora são LEITORES DE CACHE síncronos: os dados chegam de
 * daemons persistentes (SensorBus, NvidiaDaemon) e cada `poll()` apenas formata
 * o último valor recebido. Nenhum poll cria processo nem faz I/O bloqueante,
 * então um snapshot completo custa microssegundos e pode ser tirado a cada tick
 * sem penalidade — não há mais motivo para escalonar os coletores em loops de
 * frequências diferentes (a cadência real de amostragem é definida pelos ticks
 * internos do daemon).
 */
class HardwareHAL {
  constructor() {
    this.sensors = {
      cpu: { status: 'Disconnected', timestamp: 0, values: null },
      ram: { status: 'Disconnected', timestamp: 0, values: null },
      diskIo: { status: 'Disconnected', timestamp: 0, values: null },
      storage: { status: 'Disconnected', timestamp: 0, values: null },
      network: { status: 'Disconnected', timestamp: 0, values: null },
      temps: { status: 'Disconnected', timestamp: 0, values: null },
      procs: { status: 'Disconnected', timestamp: 0, values: null },
      gpu: { status: 'Disconnected', timestamp: 0, values: null },
      latency: { status: 'Disconnected', timestamp: 0, values: null }
    };
  }

  // --- STARTUP / SHUTDOWN ---
  init() {
    Logger.info('HardwareHAL', 'Inicializando daemons persistentes de telemetria...');
    SensorBus.start();
    NvidiaDaemon.start();
  }

  shutdown() {
    Logger.info('HardwareHAL', 'Encerrando daemons de telemetria...');
    SensorBus.stop();
    NvidiaDaemon.stop();
  }

  // --- POLLING (todos síncronos e sem custo de I/O) ---
  pollCpu() { this.sensors.cpu = CpuCollector.poll(); }
  pollRam() { this.sensors.ram = RamCollector.poll(); }
  pollDiskIo() { this.sensors.diskIo = DiskCollector.poll(); }
  pollLatency() { this.sensors.latency = LatencyCollector.poll(); }
  pollGpu() { this.sensors.gpu = GpuCollector.poll(); }
  pollStorage() { this.sensors.storage = StorageCollector.poll(); }
  pollNetwork() { this.sensors.network = NetworkCollector.poll(); }
  pollProcesses() { this.sensors.procs = ProcessCollector.poll(); }
  pollTemps() { this.sensors.temps = TempsCollector.poll(); }

  /**
   * Atualiza todos os sensores.
   *
   * ORDEM IMPORTA: `pollGpu()` precisa vir antes de `pollTemps()`, porque o
   * TempsCollector lê `GpuCollector.cachedGpus`/`lastUpdate` para expor a
   * temperatura da GPU e para compor sua chave de memoização.
   */
  pollAll() {
    this.pollCpu();
    this.pollRam();
    this.pollDiskIo();
    this.pollNetwork();
    this.pollLatency();
    this.pollGpu();
    this.pollTemps();
    this.pollProcesses();
    this.pollStorage();
  }

  // --- EXPORT GLOBAL SNAPSHOT ---
  getSnapshot() {
    this.pollAll();
    return this.sensors;
  }
}

export default new HardwareHAL();
