import SensorBus from './SensorBus.js';
import GpuCollector from './GpuCollector.js';
import { BaseCollector } from './BaseCollector.js';
import { createSensor, createUnavailableSensor, classifyTemperature } from '../models/SensorModel.js';

/**
 * Temperaturas vêm do SlowSensorDaemon: hwmon/zonas a cada 15s e temperatura de
 * discos a cada 120s (leitura muito custosa). A janela precisa acomodar a
 * cadência mais lenta sem marcar o dado como obsoleto indevidamente.
 */
const TEMPS_STALE_MS = 180000;

/**
 * TempsCollector — temperaturas de todos os componentes, lidas de cache.
 *
 * Antes chamava `si.cpuTemperature()` a cada 3 segundos, que no Windows dispara
 * um processo auxiliar por chamada (e frequentemente retorna nada, porque o
 * Windows não expõe temperatura de CPU sem driver dedicado). Agora todas as
 * fontes chegam pelos daemons persistentes.
 *
 * CADEIA DE PROVEDORES (em ordem de preferência):
 *   CPU     1. OHM/LibreHardwareMonitor (evento `hwmonTemps`) — preciso
 *           2. Zona térmica ACPI rotulada como CPU (evento `thermalZones`)
 *           3. Maior zona térmica ACPI disponível (aproximação)
 *   GPU     1. NvidiaDaemon via GpuCollector.cachedGpus — preciso
 *           2. OHM/LHM (`hwmonTemps.gpuTempC`)
 *   Discos  evento `diskTemps` (StorageReliabilityCounter)
 *   Sistema evento `thermalZones`
 */
class TempsCollector extends BaseCollector {
  constructor() {
    super();
    this._diskTemps = [];
    this._thermalZones = [];
    this._hwmonCpu = null;
    this._hwmonGpu = null;
    this._hwmonSource = null;

    this._lastDiskTempsUpdate = 0;
    this._lastZonesUpdate = 0;
    this._lastHwmonUpdate = 0;

    SensorBus.on('data', (payload) => {
      switch (payload.type) {
        case 'diskTemps':
          if (Array.isArray(payload.drives)) {
            this._diskTemps = payload.drives;
            this._lastDiskTempsUpdate = Date.now();
          }
          break;
        case 'thermalZones':
          if (Array.isArray(payload.zones)) {
            this._thermalZones = payload.zones;
            this._lastZonesUpdate = Date.now();
          }
          break;
        case 'hwmonTemps': {
          const cpu = payload.cpuTempC;
          const gpu = payload.gpuTempC;
          this._hwmonCpu = (cpu === null || cpu === undefined) ? null : Number(cpu);
          this._hwmonGpu = (gpu === null || gpu === undefined) ? null : Number(gpu);
          this._hwmonSource = payload.source || 'hwmon';
          this._lastHwmonUpdate = Date.now();
          break;
        }
        default:
          break;
      }
    });
  }

  _isFresh(stamp) {
    return stamp > 0 && (Date.now() - stamp) <= TEMPS_STALE_MS;
  }

  /** Escolhe a melhor leitura de temperatura de CPU disponível. */
  _resolveCpuTemp() {
    if (this._hwmonCpu !== null && this._isFresh(this._lastHwmonUpdate)) {
      const label = this._hwmonSource?.includes('Libre') ? 'lhm-wmi' : 'ohm-wmi';
      return { value: this._hwmonCpu, source: label, quality: 'high' };
    }

    if (this._thermalZones.length > 0 && this._isFresh(this._lastZonesUpdate)) {
      const cpuZone = this._thermalZones.find(z => {
        const name = String(z.zone || '').toLowerCase();
        return name.includes('cpu') || name.includes('processor');
      });
      if (cpuZone && typeof cpuZone.tempC === 'number') {
        return { value: cpuZone.tempC, source: 'acpi', quality: 'medium' };
      }
      // Sem zona rotulada: a mais quente é a aproximação mais útil.
      const hottest = this._thermalZones
        .filter(z => typeof z.tempC === 'number')
        .sort((a, b) => b.tempC - a.tempC)[0];
      if (hottest) {
        return { value: hottest.tempC, source: 'acpi', quality: 'low' };
      }
    }

    return null;