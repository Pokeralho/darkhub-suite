import React, { useState, useMemo, useEffect, useRef, useCallback } from 'react';
import { useI18n } from '../i18n/I18nProvider';
import {
  Cpu, Server, HardDrive, Network, Monitor, Zap,
  RefreshCw, AlertTriangle, PlaySquare, ShieldCheck,
  CheckCircle2, LayoutTemplate, Wifi, FileDigit, CpuIcon, Activity, List, Thermometer, Copy, Clock,
  Loader2, Filter, History as HistoryIcon, Gauge as GaugeIcon, Layers
} from '../components/icons';
import { useSystemMetrics } from '../hooks/useSystemMetrics';
import { useDeepHardware } from '../hooks/useDeepHardware';
import { HelpTip } from '../components/HelpTip';
import PageHeader from '../components/ui/PageHeader';
import AdvancedSensorsPanel from '../components/monitor/AdvancedSensorsPanel';
import LhmSensorTree from '../components/monitor/LhmSensorTree';
import SensorHistoryPanel, { formatReading } from '../components/monitor/SensorHistoryPanel';
import PowerPanel from '../components/monitor/PowerPanel';
import { Sparkline } from '../components/library/Sparkline';
import { useSensorHistory } from '../hooks/useSensorHistory';
import { pairGpus, pickPrimaryGpu, primaryGpuIndex } from '../../electron/hal/models/gpuMatch.js';
import { visibleInterval } from '../utils/visibleInterval';

const formatBytes = (bytes: number | null | undefined) => {
  if (bytes == null || isNaN(bytes)) return '--';
  if (bytes === 0) return '0 B';
  const k = 1024;
  const sizes = ['B', 'KB', 'MB', 'GB', 'TB'];
  const i = Math.floor(Math.log(bytes) / Math.log(k));
  return parseFloat((bytes / Math.pow(k, i)).toFixed(2)) + ' ' + sizes[i];
};

const PropertyRow = ({ label, value, status }: { label: string; value: React.ReactNode; status?: string }) => {
  const { t } = useI18n();
  return (
  <div className="flex justify-between items-center gap-6 min-h-9 py-2 px-4 border-b border-zinc-800/80 last:border-0 hover:bg-zinc-900/60 transition-colors">
    <span className="text-[12.5px] text-zinc-500 shrink-0">{label}</span>
    <div className="flex items-center gap-2 min-w-0">
      {status === 'Error' && <span title={t('monitor.hw.sensorReadFail', 'Falha ao ler sensor')}><AlertTriangle size={13} className="text-amber-400" /></span>}
      {status === 'OK' && <CheckCircle2 size={13} className="text-emerald-400" />}
      <span className="text-[12.5px] font-mono text-zinc-100 text-right break-all">{value ?? '--'}</span>
    </div>
  </div>
  );
};

const Skel = ({ className = '' }: { className?: string }) => (
  <span aria-hidden="true" className={`inline-block rounded bg-zinc-800/80 animate-pulse align-middle ${className}`} />
);

// Threshold tone for a reading: neutral until it crosses warn/crit.
const toneFor = (v: any, warn?: number, crit?: number) => {
  const n = Number(v);
  if (v == null || !Number.isFinite(n)) return 'text-zinc-50';
  if (crit != null && n >= crit) return 'text-red-300';
  if (warn != null && n >= warn) return 'text-amber-300';
  return 'text-zinc-50';
};

// Load bar for per-core readings: glacier, amber/red only past thresholds.
const loadBar = (v: number) => (v > 90 ? 'bg-red-400' : v > 80 ? 'bg-amber-400' : 'bg-blue-400');

const Gauge = React.memo(({ label, value, unit, history, max = 100, warn, crit, loading, note }: any) => {
  const { t } = useI18n();

  const stats = useMemo(() => {
    if (!history || history.length === 0) return { min: null, avg: null, max: null };
    const valid = history.filter((n: any) => typeof n === 'number' && !isNaN(n));
    if (valid.length === 0) return { min: null, avg: null, max: null };
    const min = Math.min(...valid);
    const max = Math.max(...valid);
    const sum = valid.reduce((a: number, b: number) => a + b, 0);
    const avg = sum / valid.length;
    return {
      min: min.toFixed(1),
      avg: avg.toFixed(1),
      max: max.toFixed(1)
    };
  }, [history]);

  return (
    <div className="bg-zinc-950 px-4 pt-3.5 pb-3 flex flex-col min-w-0">
      <div className="flex justify-between items-baseline gap-3">
        <span className="text-[12px] text-zinc-500 truncate">{label}</span>
        <span className={`font-mono text-[22px] leading-none tabular-nums whitespace-nowrap ${toneFor(value, warn, crit)}`}>
          {value != null ? <>{value}<span className="text-[12px] text-zinc-500 ml-0.5">{unit}</span></> : loading ? <Skel className="h-5 w-14" /> : <span className="text-zinc-600">--</span>}
        </span>
      </div>
      <div className="h-10 mt-3">
        {value == null && !loading && note ? <p className="text-[11.5px] leading-snug text-zinc-500">{note}</p> : null}
        <Sparkline data={history} min={0} max={max} color="var(--color-blue-400)" strokeWidth={1.25} />
      </div>
      <dl className="mt-2.5 grid grid-cols-3 text-[11px] font-mono">
        {[
          [t('monitor.stats.min', 'Mín'), stats.min],
          [t('monitor.stats.avg', 'Média'), stats.avg],
          [t('monitor.stats.max', 'Máx'), stats.max]
        ].map(([k, v], i) => (
          <div key={i} className={`flex gap-1.5 ${i === 1 ? 'justify-center' : i === 2 ? 'justify-end' : ''}`}>
            <dt className="text-zinc-600 font-sans">{k}</dt>
            <dd className="text-zinc-300">{v != null ? <>{v}<span className="text-zinc-600">{unit}</span></> : '--'}</dd>
          </div>
        ))}
      </dl>
    </div>
  );
});

const SectionBlock = ({ title, children, icon: Icon }: { title: string; children: React.ReactNode; icon?: any }) => (
  <section className="dh-card overflow-hidden">
    <div className="px-4 h-10 border-b border-zinc-800/80 flex items-center gap-2 min-w-0">
      {Icon && <Icon size={14} className="text-zinc-500 shrink-0" />}
      <h3 className="dh-section-title truncate">{title}</h3>
    </div>
    <div>
      {children}
    </div>
  </section>
);

type TabType = 'overview' | 'cpu' | 'ram' | 'gpu' | 'mobo' | 'storage' | 'network' | 'temps' | 'sensors' | 'history' | 'procs' | 'monitors' | 'os' | 'latency';

const toFixedSafe = (v: any, d: number = 1) => {
  if (v == null || typeof v !== 'number' || isNaN(v)) return undefined;
  return v.toFixed(d);
};

const formatSource = (source?: string) => {
  if (!source) return '--';
  const s = source.toLowerCase();
  if (s.includes('coretemp')) return 'CoreTemp';
  if (s.includes('lhm') || s.includes('libre')) return 'LibreHardwareMonitor';
  if (s.includes('ohm') || s.includes('openhardware')) return 'OpenHardwareMonitor';
  if (s.includes('nvidia') || s.includes('smi')) return 'NVIDIA SMI';
  if (s.includes('dts') || s.includes('thermal') || s.includes('acpi')) return 'ACPI Thermal Zone';
  if (s.includes('storage') || s.includes('smart')) return 'SMART Storage';
  if (s.includes('node')) return 'Kernel OS';
  if (s.includes('wmi')) return 'Windows WMI';
  return source.toUpperCase();
};

const isVirtualNet = (n: any) => {
  if (n?.virtual) return true;
  const name = `${n?.ifaceName || ''} ${n?.iface || ''} ${n?.type || ''}`.toLowerCase();
  return /vethernet|hyper-v|wsl|loopback|isatap|teredo|tap|vpn|tailscale|zerotier|bluetooth|pseudo|npcap|virtual|vmware|virtualbox/.test(name);
};

const SystemMonitor = () => {
  const { t, lang } = useI18n();
  const [activeTab, setActiveTab] = useState<TabType>('overview');

  const metrics = useSystemMetrics();
  const { categories, loadingMap, errorMap, fetchCategory, refreshCategory } = useDeepHardware();

  const [benchmarkResult, setBenchmarkResult] = useState<{mops: string, time: string} | null>(null);
  const [isBenchmarking, setIsBenchmarking] = useState(false);
  const [procSearch, setProcSearch] = useState('');
  const [driverSearch, setDriverSearch] = useState('');
  const [filterVirtualNet, setFilterVirtualNet] = useState(true);

  // In-app toast notification to replace alert()
  const [toast, setToast] = useState<{ message: string; type: 'success' | 'error' | 'info' } | null>(null);

  const toastTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => () => {
    if (toastTimerRef.current) clearTimeout(toastTimerRef.current);
  }, []);

  const showToast = useCallback((message: string, type: 'success' | 'error' | 'info' = 'info') => {
    setToast({ message, type });
    if (toastTimerRef.current) clearTimeout(toastTimerRef.current);
    toastTimerRef.current = setTimeout(() => {
      toastTimerRef.current = null;
      setToast(prev => (prev?.message === message ? null : prev));
    }, 4000);
  }, []);

  // Self-consumption of DarkHub Suite
  const [darkhubUsage, setDarkhubUsage] = useState<{
    totalCpuPercent: number;
    totalWorkingSetMb: number;
    processes: Array<{ pid: number; type: string; name: string; cpuPercent: number; workingSetMb: number }>;
  } | null>(null);

  // Lazy loading by active tab
  useEffect(() => {
    const deepTabs = ['cpu', 'ram', 'gpu', 'mobo', 'storage', 'network', 'monitors', 'os'];
    if (deepTabs.includes(activeTab)) {
      fetchCategory(activeTab);
    }
  }, [activeTab, fetchCategory]);

  // Enable process polling only when procs tab is open. The cleanup already
  // disables it, so only the procs tab needs to send anything.
  const isProcsTab = activeTab === 'procs';
  useEffect(() => {
    if (!isProcsTab) return;
    const sys = window.darkhub?.system as { enableProcessTracking?: (on: boolean) => unknown } | undefined;
    sys?.enableProcessTracking?.(true);
    return () => {
      sys?.enableProcessTracking?.(false);
    };
  }, [isProcsTab]);

  // DarkHub resource usage polling on overview tab
  const isOverviewTab = activeTab === 'overview';
  useEffect(() => {
    if (!isOverviewTab) return;

    let mounted = true;
    const fetchUsage = async () => {
      try {
        const usage = await window.darkhub?.app?.getResourceUsage?.();
        if (mounted && usage?.ok) {
          setDarkhubUsage({
            totalCpuPercent: Number(usage.totalCpuPercent ?? 0),
            totalWorkingSetMb: Number(usage.totalWorkingSetMb ?? 0),
            processes: (usage.processes || []).map((p: any) => ({ ...p, name: String(p?.name ?? '') }))
          });
        }
      } catch (err) {
        console.warn('Failed to get app resource usage', err);
      }
    };

    fetchUsage();
    const stopPolling = visibleInterval(fetchUsage, 3000);
    return () => {
      mounted = false;
      stopPolling();
    };
  }, [isOverviewTab]);

  const cpuLoadHistory = useSensorHistory(metrics?.cpu?.values?.currentLoad?.value, 60, metrics);
  const ramUseHistory = useSensorHistory(metrics?.ram?.values?.percent?.value, 60, metrics);
  // hybrid / multi-GPU: the discrete card, not the first adapter listed
  const mainGpu: any = pickPrimaryGpu(metrics?.gpu?.values?.gpus);
  const gpuUtilHistory = useSensorHistory(mainGpu?.utilization?.value, 60, metrics);
  const diskActHistory = useSensorHistory(metrics?.diskIo?.values?.activity?.value, 60, metrics);
  const tempHistory = useSensorHistory(metrics?.temps?.values?.main?.value, 60, metrics);
  const dpcHistory = useSensorHistory(metrics?.latency?.values?.dpcsQueued?.value, 60, metrics);
  // time the CPU spends in driver callbacks: what delays games and audio, unlike the number of calls per second
  const lat = metrics?.latency?.values;
  const kernelPct: number | null = lat?.percentDpc?.value != null && lat?.percentInt?.value != null ? lat.percentDpc.value + lat.percentInt.value : null;
  const kernelHistory = useSensorHistory(kernelPct, 60, metrics);

  const handleBenchmark = async () => {
    if (window.darkhub) {
      setIsBenchmarking(true);
      setBenchmarkResult(null);
      try {
        const res = await window.darkhub?.system?.runBenchmark?.();
        if (res?.ok) {
          setBenchmarkResult({ mops: res.mops, time: res.time });
          showToast(`${t('monitor.benchmarkSuccess', 'Benchmark concluído com sucesso!')} ${res.mops} MOPS (${res.time}ms)`, 'success');
        } else {
          showToast(t('monitor.benchmarkFailed', 'Falha no benchmark: ') + (res?.error ?? ''), 'error');
        }
      } catch (e) {
        console.error('Benchmark error', e);
        showToast(t('monitor.hw.benchmarkUnexpected', 'Erro inesperado ao executar o benchmark.'), 'error');
      } finally {
        setIsBenchmarking(false);
      }
    }
  };

  const generateReport = async () => {
    // the static data is loaded per tab: ask for what the report needs, it is cached afterwards
    const deep = async (key: string) => {
      if (categories[key]?.data) return categories[key].data;
      try { return ((await window.darkhub?.system?.getDeepCategory?.(key)) as any)?.data ?? null; } catch { return null; }
    };
    const [cpu, ram, gpus, mobo, disks, os] = await Promise.all(['cpu', 'ram', 'gpu', 'mobo', 'storage', 'os'].map(deep));
    const m = metrics;
    const fmt = (v: any, unit: string) => formatReading(v, unit, lang);
    const list = (x: any) => (Array.isArray(x) ? x : []);
    const lines = [
      `DarkHub Suite ${__APP_VERSION__} - ${new Date().toLocaleString(lang)}`, '',
      `[${t('monitor.tab.os', 'Sistema Operacional')}]`, `${os?.distro ?? '--'} ${os?.windowsDetails?.DisplayVersion ?? ''} (build ${os?.windowsDetails?.CurrentBuildNumber ?? os?.build ?? '--'})`, '',
      `[${t('monitor.tab.mobo', 'Placa-Mãe & BIOS')}]`, `${mobo?.manufacturer ?? ''} ${mobo?.model ?? '--'}, BIOS ${mobo?.biosVersion ?? '--'}`, '',
      '[CPU]', `${cpu?.manufacturer ?? ''} ${cpu?.brand ?? '--'}`.trim(),
      `${fmt(m?.cpu?.values?.currentLoad?.value, '%')}, ${fmt(m?.temps?.values?.main?.value, '°C')}, ${fmt(m?.temps?.values?.cpuPowerW, 'W')}`, '',
      '[RAM]', `${formatBytes(m?.ram?.values?.used?.value)} / ${formatBytes(m?.ram?.values?.total?.value)} (${fmt(m?.ram?.values?.percent?.value, '%')})`,
      ...list(ram).map((d: any) => `${d.bank || 'DIMM'}: ${formatBytes(d.size)} ${d.type ?? ''} ${d.clockSpeed ? `${d.clockSpeed} MT/s` : ''} ${d.manufacturer ?? ''} ${d.partNum ?? ''}`.trim()), '',
      '[GPU]', ...list(m?.gpu?.values?.gpus).map((g: any) => `${g.name}: ${fmt(g.utilization?.value, '%')}, ${fmt(g.temperature?.value, '°C')}, ${fmt(g.clockCore?.value, 'MHz')}, ${fmt(g.powerDraw?.value, 'W')}, VRAM ${g.vramUsed?.value ?? '--'} / ${g.vramTotal?.value ?? '--'} MB`),
      ...list(gpus).map((g: any) => `Driver ${g.model ?? ''}: ${g.driverVersion ?? '--'}`), '',
      `[${t('monitor.tab.storage', 'Armazenamento')}]`, ...list(disks).map((d: any) => `${d.name || d.device}: ${formatBytes(d.size)} ${d.type ?? ''} ${d.interfaceType ?? ''}, SMART ${d.smartStatus ?? '--'}`)
    ];
    const temps = list(m?.temps?.values?.probes).filter((p: any) => p.temperature?.value != null);
    if (temps.length) lines.push('', `[${t('monitor.tab.temps', 'Temperaturas')}]`, ...temps.map((p: any) => `${p.name}: ${fmt(p.temperature.value, '°C')}`));
    try {
      await navigator.clipboard.writeText(lines.join('\r\n'));
      showToast(t('monitor.reportCopied', 'Relatório copiado para a área de transferência!'), 'success');
    } catch {
      showToast(t('monitor.reportFailed', 'Não foi possível copiar o relatório.'), 'error');
    }
  };

  const isCurrentTabLoading = Boolean(loadingMap[activeTab]);

  // the other tabs are live: there is nothing to refresh in them
  const canRefresh = ['cpu', 'ram', 'gpu', 'mobo', 'storage', 'network', 'monitors', 'os'].includes(activeTab);

  const renderTabs = () => {
    const tabs = [
      { id: 'overview', icon: Activity, label: t('monitor.tab.overview', 'Visão Geral') },
      { id: 'cpu', icon: Cpu, label: t('monitor.tab.cpu', 'Processador (CPU)') },
      { id: 'gpu', icon: Monitor, label: t('monitor.tab.gpu', 'Placas de Vídeo (GPU)') },
      { id: 'ram', icon: Server, label: t('monitor.tab.ram', 'Memória (RAM)') },
      { id: 'storage', icon: HardDrive, label: t('monitor.tab.storage', 'Armazenamento') },
      { id: 'network', icon: Network, label: t('monitor.tab.network', 'Rede') },
      { id: 'temps', icon: Thermometer, label: t('monitor.tab.temps', 'Temperaturas') },
      { id: 'sensors', icon: GaugeIcon, label: t('monitor.tab.sensors', 'Todos os sensores') },
      { id: 'history', icon: HistoryIcon, label: t('monitor.tab.history', 'Histórico e alertas') },
      { id: 'latency', icon: Clock, label: t('monitor.tab.latency', 'Latência DPC/ISR') },
      { id: 'procs', icon: List, label: t('monitor.tab.procs', 'Processos') },
      { id: 'monitors', icon: LayoutTemplate, label: t('monitor.tab.displays', 'Monitores') },
      { id: 'mobo', icon: LayoutTemplate, label: t('monitor.tab.mobo', 'Placa-Mãe & BIOS') },
      { id: 'os', icon: FileDigit, label: t('monitor.tab.os', 'Sistema Operacional') }
    ];

    return (
      <nav aria-label={t('monitor.title', 'Monitor de Sistema')} className="flex flex-col w-full md:w-56 shrink-0 overflow-y-auto custom-scrollbar">
        <div className="flex flex-col gap-0.5">
          {tabs.map(tab => {
            const active = activeTab === tab.id;
            return (
              <button
                key={tab.id}
                onClick={() => setActiveTab(tab.id as TabType)}
                aria-current={active ? 'page' : undefined}
                className={`flex items-center gap-2.5 h-8 px-2.5 rounded-md text-[12.5px] text-left transition-colors ${
                  active ? 'bg-zinc-900 text-zinc-50 font-medium' : 'text-zinc-400 hover:bg-zinc-900/60 hover:text-zinc-200'
                }`}
              >
                <tab.icon size={15} className={`shrink-0 ${active ? 'text-blue-300' : 'text-zinc-500'}`} />
                <span className="truncate">{tab.label}</span>
              </button>
            );
          })}
        </div>

        <div className="mt-4 pt-4 border-t border-zinc-800/80 space-y-2 pb-4">
          <button onClick={handleBenchmark} disabled={isBenchmarking} className="dh-btn dh-btn-primary w-full">
            {isBenchmarking ? <Loader2 size={14} className="animate-spin" /> : <PlaySquare size={14} />}
            <span className="truncate">{isBenchmarking ? t('monitor.running', 'Executando...') : t('monitor.runBenchmark', 'Executar Benchmark de CPU')}</span>
          </button>

          <div className="flex flex-col gap-2">
            {canRefresh && (
              <button onClick={() => refreshCategory(activeTab)} disabled={isCurrentTabLoading} className="dh-btn w-full">
                <RefreshCw size={13} className={isCurrentTabLoading ? 'animate-spin' : ''} />
                <span className="truncate">{t('monitor.refreshSensors', 'Atualizar')}</span>
              </button>
            )}
            <button onClick={() => void generateReport()} className="dh-btn w-full">
              <Copy size={13} />
              <span className="truncate">{t('monitor.copyReport', 'Copiar Relatório')}</span>
            </button>
          </div>

          {benchmarkResult && (
            <dl className="animate-in rounded-lg border border-zinc-800/80 px-3 py-2.5 flex items-baseline justify-between">
              <dt className="text-[11.5px] text-zinc-500">{t('monitor.hw.benchmark', 'Benchmark')}</dt>
              <dd className="font-mono text-right">
                <span className="text-[16px] text-zinc-50">{benchmarkResult.mops}</span><span className="text-[11px] text-zinc-500"> MOPS</span>
                <span className="block text-[11px] text-zinc-500">{benchmarkResult.time} ms</span>
              </dd>
            </dl>
          )}
        </div>
      </nav>
    );
  };

  const renderTabLoadingState = () => (
    <div className="space-y-4" aria-busy="true" aria-label={t('monitor.tabLoading', 'Carregando dados desta seção...')}>
      {[6, 3].map((rows, b) => (
        <div key={b} className="dh-card overflow-hidden">
          <div className="px-4 h-10 border-b border-zinc-800/80 flex items-center"><Skel className="h-3 w-40" /></div>
          {Array.from({ length: rows }).map((_, i) => (
            <div key={i} className="flex justify-between items-center h-9 px-4 border-b border-zinc-800/80 last:border-0">
              <Skel className="h-2.5 w-32" />
              <Skel className="h-2.5 w-24" />
            </div>
          ))}
        </div>
      ))}
    </div>
  );

  const renderTabErrorState = (tabKey: string) => (
    <div role="alert" className="dh-card p-4 flex items-start gap-3">
      <AlertTriangle size={16} className="text-red-400 shrink-0 mt-0.5" />
      <div className="min-w-0">
        <h3 className="dh-section-title">{t('monitor.tabError', 'Falha ao obter dados desta seção')}</h3>
        <p className="mt-1 text-[12.5px] text-red-300 break-words">{errorMap[tabKey] || t('monitor.hw.tabErrorFallback', 'O Windows não retornou os dados para esta categoria.')}</p>
        <button onClick={() => refreshCategory(tabKey)} className="dh-btn dh-btn-sm mt-3">
          <RefreshCw size={13} />
          {t('monitor.tabRetry', 'Tentar Novamente')}
        </button>
      </div>
    </div>
  );

  const renderContent = () => {
    switch (activeTab) {
      case 'overview': {
        const cores = metrics?.cpu?.values?.coresLoad || [];
        return (
          <div className="space-y-6 animate-in">
            <section aria-labelledby="mon-realtime">
              <h2 id="mon-realtime" className="dh-section-title mb-3">
                {t('monitor.overview.realtime', 'Painel de Sensores (Tempo Real)')}
              </h2>
              <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-px rounded-xl border border-zinc-800/80 bg-zinc-800/70 overflow-hidden">
                <Gauge loading={!metrics?.cpu?.timestamp} label={t('monitor.gauge.cpuLoad', 'Carga da CPU')} value={toFixedSafe(metrics?.cpu?.values?.currentLoad?.value, 1)} unit="%" history={cpuLoadHistory} warn={85} crit={95} />
                <Gauge loading={!metrics?.ram?.timestamp} label={t('monitor.gauge.ramUsage', 'Uso de RAM')} value={toFixedSafe(metrics?.ram?.values?.percent?.value, 1)} unit="%" history={ramUseHistory} warn={80} crit={90} />
                <Gauge loading={!metrics?.gpu?.timestamp} label={t('monitor.gauge.gpuUtil', 'Uso da GPU')} value={toFixedSafe(mainGpu?.utilization?.value, 1)} unit="%" history={gpuUtilHistory} />
                <Gauge loading={!metrics?.diskIo?.timestamp} label={t('monitor.gauge.diskAct', 'Atividade do Disco')} value={toFixedSafe(metrics?.diskIo?.values?.activity?.value, 1)} unit="%" history={diskActHistory} warn={95} />
                <Gauge loading={!metrics?.temps?.timestamp} label={t('monitor.gauge.cpuTemp', 'Temp. da CPU')} value={toFixedSafe(metrics?.temps?.values?.main?.value, 0)} unit="°C" history={tempHistory} warn={80} crit={90} note={t('monitor.gauge.cpuTempNote', 'Precisa dos sensores avançados e do DarkHub como administrador.')} />
                <Gauge loading={!metrics?.latency?.timestamp} label={t('monitor.gauge.kernel', 'Tempo em drivers (DPC/ISR)')} value={toFixedSafe(kernelPct, 2)} unit="%" history={kernelHistory} max={Math.max(5, ...kernelHistory)} warn={3} crit={8} />
              </div>
            </section>

            {/* Compact Per-Core CPU Preview */}
            {cores.length > 0 && (
              <SectionBlock title={t('monitor.hw.overview.perCoreLoad', 'Distribuição de Carga por Núcleo')} icon={Zap}>
                <div className="px-4 py-3 grid grid-cols-4 sm:grid-cols-6 md:grid-cols-8 lg:grid-cols-12 gap-x-4 gap-y-3">
                  {cores.map((core: any, idx: number) => {
                    const val: number | null = core?.value ?? null;
                    return (
                      <div key={idx} className="min-w-0">
                        <div className="flex justify-between text-[11px] mb-1">
                          <span className="text-zinc-600 font-mono">C{idx}</span>
                          <span className="font-mono text-zinc-200 tabular-nums">{val == null ? '--' : toFixedSafe(val, 0)}</span>
                        </div>
                        <div className="w-full bg-zinc-800 rounded-full h-[3px] overflow-hidden">
                          <div className={`${loadBar(val ?? 0)} h-full transition-all duration-300`} style={{ width: `${val == null ? 0 : Math.min(100, Math.max(3, val))}%` }} />
                        </div>
                      </div>
                    );
                  })}
                </div>
              </SectionBlock>
            )}

            {/* DarkHub Suite Self-Consumption */}
            <section className="dh-card overflow-hidden" aria-labelledby="mon-selfuse">
              <div className="px-4 py-3 border-b border-zinc-800/80">
                <h3 id="mon-selfuse" className="dh-section-title">
                  {t('monitor.darkhubUsage.title', 'Consumo do DarkHub Suite')}
                </h3>
                <p className="dh-help">
                  {t('monitor.darkhubUsage.desc', 'Pegada de recursos em tempo real do próprio aplicativo')}
                </p>
              </div>

              <dl className="grid grid-cols-1 sm:grid-cols-3 gap-px bg-zinc-800/70">
                {[
                  { label: t('monitor.darkhubUsage.cpu', 'Uso de CPU'), value: darkhubUsage ? darkhubUsage.totalCpuPercent : null, unit: '%', hint: t('monitor.darkhubUsage.cpuHint', 'Threads de renderização e main') },
                  { label: t('monitor.darkhubUsage.ram', 'Memória RAM'), value: darkhubUsage ? darkhubUsage.totalWorkingSetMb : null, unit: ' MB', hint: t('monitor.darkhubUsage.ramHint', 'Working Set (processos somados)') },
                  { label: t('monitor.darkhubUsage.procs', 'Processos Ativos'), value: darkhubUsage ? darkhubUsage.processes.length : null, unit: '', hint: t('monitor.darkhubUsage.procsHint', 'Main, Renderer & GPU') }
                ].map((m, i) => (
                  <div key={i} className="bg-zinc-900 px-4 py-3 min-w-0">
                    <dt className="text-[12px] text-zinc-500">{m.label}</dt>
                    <dd className="mt-1.5 font-mono text-[20px] leading-none text-zinc-50 tabular-nums">
                      {m.value != null ? <>{m.value}<span className="text-[12px] text-zinc-500">{m.unit}</span></> : <Skel className="h-5 w-14" />}
                    </dd>
                    <dd className="mt-1.5 text-[11px] text-zinc-500 truncate">{m.hint}</dd>
                  </div>
                ))}
              </dl>

              {darkhubUsage && darkhubUsage.processes.length > 0 && (
                <div className="px-4 py-3 border-t border-zinc-800/80">
                  <div className="text-[11.5px] text-zinc-500 mb-1.5">
                    {t('monitor.darkhubUsage.internalProcs', 'Processos Internos:').replace(/:\s*$/, '')}
                  </div>
                  <ul className="grid grid-cols-1 sm:grid-cols-2 md:grid-cols-3 gap-x-6">
                    {darkhubUsage.processes.map((p, idx) => (
                      <li key={idx} className="flex items-center justify-between gap-2 py-1.5 border-b border-zinc-800/60 text-[11.5px] font-mono">
                        <span className="text-zinc-300 capitalize truncate" title={`${p.type} (${p.pid})`}>
                          {p.type || p.name || t('monitor.hw.overview.process', 'Process')} <span className="text-zinc-600">{p.pid}</span>
                        </span>
                        <span className="text-zinc-400 shrink-0 tabular-nums">
                          {p.workingSetMb}<span className="text-zinc-600"> MB</span> · {p.cpuPercent}<span className="text-zinc-600">%</span>
                        </span>
                      </li>
                    ))}
                  </ul>
                </div>
              )}
            </section>
          </div>
        );
      }

      case 'cpu': {
        if (loadingMap['cpu'] && !categories['cpu']) return renderTabLoadingState();
        if (errorMap['cpu']) return renderTabErrorState('cpu');

        const d = categories.cpu?.data || {};
        const r = metrics?.cpu?.values || {};
        const tv = metrics?.temps?.values || {};
        const clocks: { name: string; mhz: number }[] = tv.cpuClocks || [];
        const coreTemps: { name: string; temp: number }[] = tv.cpuCores || [];

        return (
          <div className="space-y-4 animate-in">
            <SectionBlock title={t('monitor.hw.cpu.perCorePerf', 'Desempenho por Núcleo')} icon={Zap}>
              <div className="px-4 py-3 grid grid-cols-2 sm:grid-cols-4 lg:grid-cols-6 gap-x-5 gap-y-3.5">
                {r.coresLoad?.map((core: any, idx: number) => {
                  const val: number | null = core?.value ?? null;
                  return (
                    <div key={idx} className="min-w-0">
                      <div className="flex justify-between text-[11.5px] mb-1.5">
                        <span className="text-zinc-500">Core <span className="font-mono">{idx}</span></span>
                        <span className="font-mono text-zinc-100 tabular-nums">{val == null ? '--' : <>{toFixedSafe(val, 1)}<span className="text-zinc-500">%</span></>}</span>
                      </div>
                      <div className="w-full bg-zinc-800 rounded-full h-[3px] overflow-hidden">
                        <div className={`${loadBar(val ?? 0)} h-full transition-all duration-300`} style={{ width: `${val ?? 0}%` }} />
                      </div>
                    </div>
                  );
                })}
                {(!r.coresLoad || r.coresLoad.length === 0) && Array.from({ length: 8 }).map((_, i) => (
                  <div key={i} className="space-y-2" aria-hidden="true"><Skel className="h-2.5 w-full" /><Skel className="h-[3px] w-full" /></div>
                ))}
              </div>
            </SectionBlock>

            <SectionBlock title={t('monitor.hw.cpu.live', 'Leituras ao vivo')} icon={Activity}>
              <PropertyRow label={t('monitor.gauge.cpuLoad', 'Carga da CPU')} value={formatReading(r.currentLoad?.value, '%', lang)} />
              <PropertyRow label={t('monitor.gauge.cpuTemp', 'Temp. da CPU')} value={formatReading(tv.main?.value, '°C', lang)} />
              <PropertyRow label={t('monitor.hw.cpu.clockNow', 'Clock atual (núcleo mais rápido)')} value={formatReading(clocks.length ? Math.max(...clocks.map((c) => c.mhz)) : null, 'MHz', lang)} />
              <PropertyRow label={t('monitor.hw.cpu.powerNow', 'Consumo')} value={formatReading(tv.cpuPowerW, 'W', lang)} />
              {clocks.length > 0 || coreTemps.length > 0 ? (
                <div className="px-4 py-3 grid grid-cols-2 sm:grid-cols-4 lg:grid-cols-6 gap-x-5 gap-y-2 text-[11.5px]">
                  {[...new Set([...clocks.map((c) => c.name), ...coreTemps.map((c) => c.name)])].map((name) => {
                    const c = clocks.find((x) => x.name === name);
                    const d = coreTemps.find((x) => x.name === name);
                    return <div key={name} className="min-w-0"><span className="block text-zinc-500 truncate">{name}</span><span className="font-mono text-zinc-200 tabular-nums">{[c && formatReading(c.mhz, 'MHz', lang), d && formatReading(d.temp, '°C', lang)].filter(Boolean).join(' · ')}</span></div>;
                  })}
                </div>
              ) : <p className="dh-help px-4 py-3">{t('monitor.hw.cpu.needsAdvanced', 'Temperatura, clock e consumo vêm dos sensores avançados, com o driver PawnIO e o DarkHub aberto como administrador. Veja a aba Temperaturas.')}</p>}
            </SectionBlock>

            <SectionBlock title={t('monitor.hw.cpu.topology', 'Topologia e Clocks')} icon={CpuIcon}>
              <PropertyRow label={t('monitor.model', 'Modelo')} value={`${d.manufacturer ?? ''} ${d.brand ?? ''}`} />
              <PropertyRow label={t('monitor.hw.cpu.familyModelStepping', 'Família / Model / Stepping')} value={`${d.family ?? '--'} / ${d.model ?? '--'} / ${d.stepping ?? '--'}`} />
              <PropertyRow label={t('monitor.hw.cpu.socket', 'Soquete')} value={d.socket} />
              <PropertyRow label={t('monitor.hw.cpu.coresThreads', 'Núcleos (Threads)')} value={t('monitor.hw.cpu.physLogical', '{p} Físicos / {l} Lógicos').replace('{p}', String(d.physicalCores ?? '--')).replace('{l}', String(d.cores ?? '--'))} />
              <PropertyRow label={t('monitor.hw.cpu.baseFreq', 'Frequência Base')} value={d.speedBase ? `${d.speedBase} GHz` : '--'} />
              <PropertyRow label={t('monitor.hw.cpu.turboFreq', 'Frequência Turbo Max')} value={d.speedMax ? `${d.speedMax} GHz` : '--'} />
            </SectionBlock>

            <SectionBlock title={t('monitor.hw.cpu.cacheHierarchy', 'Hierarquia de Cache')} icon={Server}>
              <PropertyRow label={t('monitor.hw.cpu.cacheL1', 'Cache L1 (Dados + Instrução)')} value={d.cache?.l1d ? formatBytes(d.cache.l1d + (d.cache.l1i || 0)) : '--'} />
              <PropertyRow label="Cache L2" value={d.cache?.l2 ? formatBytes(d.cache.l2) : '--'} />
              <PropertyRow label="Cache L3" value={d.cache?.l3 ? formatBytes(d.cache.l3) : '--'} />
            </SectionBlock>
          </div>
        );
      }

      case 'ram': {
        if (loadingMap['ram'] && !categories['ram']) return renderTabLoadingState();
        if (errorMap['ram']) return renderTabErrorState('ram');

        const list = (categories.ram || categories.memory)?.data || [];
        const r = metrics?.ram?.values || {};
        return (
          <div className="space-y-4 animate-in">
             <SectionBlock title={t('monitor.hw.ram.overview', 'Visão Geral de Memória')} icon={Activity}>
              <PropertyRow label={t('monitor.hw.ram.liveUsage', 'Uso em Tempo Real')} value={r.percent?.value != null ? `${toFixedSafe(r.percent.value, 1)}% (${formatBytes(r.used?.value)} / ${formatBytes(r.total?.value)})` : '--'} />
              <div className="px-4 pb-3">
                <div className="w-full bg-zinc-800 rounded-full h-[3px] overflow-hidden">
                  <div className={`${Number(r.percent?.value) >= 90 ? 'bg-red-400' : Number(r.percent?.value) >= 80 ? 'bg-amber-400' : 'bg-blue-400'} h-full transition-all duration-500`} style={{ width: r.percent?.value ? `${r.percent.value}%` : '0%' }}></div>
                </div>
              </div>
            </SectionBlock>

            {list.map((m: any, idx: number) => (
              <SectionBlock key={idx} title={t('monitor.hw.ram.slotTitle', 'Slot Físico: {name}').replace('{name}', m.bank || `DIMM ${idx+1}`)} icon={Server}>
                <PropertyRow label={t('monitor.hw.manufacturer', 'Fabricante')} value={m.manufacturer || t('monitor.hw.unknown', 'Desconhecido')} />
                <PropertyRow label={t('monitor.hw.ram.type', 'Tipo de Memória')} value={m.type || t('monitor.hw.unknown', 'Desconhecido')} />
                <PropertyRow label={t('monitor.hw.ram.size', 'Tamanho')} value={formatBytes(m.size)} />
                <PropertyRow label={t('monitor.hw.ram.effectiveFreq', 'Frequência Efetiva')} value={m.clockSpeed ? `${m.clockSpeed} MHz` : '--'} />
                <PropertyRow label={t('monitor.hw.ram.formFactor', 'Formato (Form Factor)')} value={m.formFactor || '--'} />
                <PropertyRow label="Part Number" value={m.partNum || '--'} />
              </SectionBlock>
            ))}
          </div>
        );
      }

      case 'gpu': {
        if (loadingMap['gpu'] && !categories['gpu']) return renderTabLoadingState();
        if (errorMap['gpu']) return renderTabErrorState('gpu');

        const staticList = categories.gpu?.data || [];
        const realtimeList = metrics?.gpu?.values?.gpus || [];
        // same pairing as the collectors: a 4060 never shows the readings of a 4060 Ti, two equal cards get one each
        const live = pairGpus(staticList.map((g: any) => `${g.vendor || ''} ${g.model || ''}`), realtimeList.map((g: any) => g.name));

        return (
           <div className="space-y-4 animate-in">
            {staticList.map((g: any, idx: number) => {
              const rt = realtimeList[live[idx]] || {};
              const utilVal = rt.utilization?.value;
              return (
                <div key={idx} className="space-y-4">
                  <SectionBlock title={t('monitor.hw.gpu.adapterTitle', 'Adaptador Gráfico {n}: {name}').replace('{n}', String(idx+1)).replace('{name}', String(g.model || g.vendor || ''))} icon={Monitor}>
                    <PropertyRow label={t('monitor.hw.gpu.usage', 'Uso de GPU')} value={formatReading(utilVal, '%', lang)} />
                    <div className="px-4 pb-3 border-b border-zinc-800/80">
                      <div className="w-full bg-zinc-800 rounded-full h-[3px] overflow-hidden">
                        <div className="bg-blue-400 h-full transition-all" style={{ width: `${utilVal || 0}%` }}></div>
                      </div>
                    </div>
                    <PropertyRow label={t('monitor.hw.gpu.temp', 'Temperatura da GPU')} value={formatReading(rt.temperature?.value, '°C', lang)} />
                    {rt.hotspot?.value != null && <PropertyRow label={t('monitor.adv.hotspot', 'GPU hot spot')} value={formatReading(rt.hotspot.value, '°C', lang)} />}
                    {rt.memoryTemp?.value != null && <PropertyRow label={t('monitor.adv.vram', 'GPU memory')} value={formatReading(rt.memoryTemp.value, '°C', lang)} />}
                    <PropertyRow label={t('monitor.hw.gpu.clockCore', 'Clock do núcleo')} value={formatReading(rt.clockCore?.value, 'MHz', lang)} />
                    <PropertyRow label={t('monitor.hw.gpu.clockMemory', 'Clock da memória')} value={formatReading(rt.clockMemory?.value, 'MHz', lang)} />
                    <PropertyRow label={t('monitor.hw.gpu.power', 'Consumo')} value={formatReading(rt.powerDraw?.value, 'W', lang)} />
                    <PropertyRow label={t('monitor.hw.gpu.fan', 'Ventoinha')} value={[formatReading(rt.fanSpeed?.value, '%', lang), rt.fanRpm?.value != null ? formatReading(Math.round(rt.fanRpm.value), 'RPM', lang) : ''].filter(Boolean).join(' · ')} />
                    <PropertyRow label={t('monitor.hw.gpu.vramUsed', 'VRAM Usada')} value={rt.vramUsed?.value != null ? `${Math.round(rt.vramUsed.value)} MB` : '--'} />
                    <PropertyRow label={t('monitor.hw.gpu.vramTotal', 'VRAM Total (Dedicada)')} value={rt.vramTotal?.value != null ? `${rt.vramTotal.value} MB` : g.vram ? `${g.vram} MB` : '--'} />
                  </SectionBlock>

                  <SectionBlock title={t('monitor.hw.gpu.archDriver', 'Arquitetura & Detalhes do Driver')} icon={ShieldCheck}>
                    <PropertyRow label={t('monitor.hw.gpu.driverVersion', 'Versão do Driver')} value={g.driverVersion || '--'} />
                    <PropertyRow label={t('monitor.hw.gpu.driverDate', 'Data do Driver')} value={/^\d{2}-\d{2}-\d{4}$/.test(g.driverDate || '') ? new Date(Number(g.driverDate.slice(6)), Number(g.driverDate.slice(0, 2)) - 1, Number(g.driverDate.slice(3, 5))).toLocaleDateString(lang) : g.driverDate || '--'} />
                    <PropertyRow label={t('monitor.hw.gpu.videoProcessor', 'Processador de Vídeo')} value={g.videoProcessor || '--'} />
                    <PropertyRow label={t('monitor.hw.gpu.archId', 'ID de Arquitetura (WMI)')} value={g.architecture || '--'} />
                    <PropertyRow label={t('monitor.hw.gpu.bus', 'Interface de Barramento')} value={g.bus || '--'} />
                    <PropertyRow label="Sub-Device ID" value={g.subDeviceId || '--'} />
                    <PropertyRow label={t('monitor.hw.gpu.currentRefresh', 'Taxa de Atualização Atual')} value={g.refreshRate ? `${g.refreshRate} Hz` : '--'} />
                  </SectionBlock>
                </div>
              );
            })}
            {staticList.length === 0 && <p className="text-[12.5px] text-zinc-500 py-6">{t('monitor.hw.gpu.none', 'Nenhum adaptador gráfico detectado.')}</p>}
          </div>
        );
      }

      case 'temps': {
        const probes = metrics?.temps?.values?.probes || [];
        const mainTemp = metrics?.temps?.values?.main;
        const cpuTempUnavailable = !mainTemp || mainTemp.availability !== 'available' || mainTemp.value == null;

        const categoriesGroup: Record<string, { title: string; icon: any; items: any[] }> = {
          cpu: { title: t('monitor.hw.temps.cpu', 'Processador'), icon: Cpu, items: [] },
          gpu: { title: t('monitor.hw.temps.gpu', 'Placa de Vídeo'), icon: Monitor, items: [] },
          storage: { title: t('monitor.tab.storage', 'Armazenamento'), icon: HardDrive, items: [] },
          system: { title: t('monitor.hw.temps.system', 'Placa-Mãe & Sistema'), icon: Server, items: [] }
        };

        probes.forEach((p: any) => {
          const cat = p.category || 'system';
          if (categoriesGroup[cat]) {
            categoriesGroup[cat].items.push(p);
          } else {
            categoriesGroup['system'].items.push(p);
          }
        });

        const getTempStyle = (sensor: any) => {
          const status = sensor?.status || 'OK';

          if (status === 'Critical') {
            return { text: 'text-red-300', bar: 'bg-red-400', label: t('monitor.temps.critical', 'Crítico'), labelTone: 'text-red-300' };
          }
          if (status === 'Hot') {
            return { text: 'text-amber-300', bar: 'bg-amber-400', label: t('monitor.temps.warm', 'Quente'), labelTone: 'text-amber-300' };
          }
          return { text: 'text-zinc-50', bar: 'bg-blue-400', label: t('monitor.temps.optimal', 'Normal'), labelTone: 'text-zinc-500' };
        };

        const primaryGpu = mainGpu;
        // GPU probes are listed in the same order as the GPUs
        const gpuProbe = probes.filter((p: any) => p.category === 'gpu')[Math.max(0, primaryGpuIndex(metrics?.gpu?.values?.gpus))];
        const gpuTempObj = gpuProbe?.temperature;
        const gpuStyle = getTempStyle(gpuTempObj);

        return (
          <div className="space-y-6 animate-in">
            {cpuTempUnavailable && (
              <div role="note" className="rounded-lg border border-amber-500/25 bg-amber-500/[0.04] px-4 py-3 flex items-start gap-3">
                <AlertTriangle size={15} className="text-amber-400 shrink-0 mt-0.5" />
                <div>
                  <p className="text-[12.5px] font-medium text-amber-200">
                    {t('monitor.temps.unavailableTitle', 'Temperatura da CPU indisponível')}
                  </p>
                  <p className="dh-help mt-1 max-w-[75ch]">
                    {metrics?.temps?.values?.lhm && !metrics.temps.values.lhm.admin
                      ? t('monitor.temps.unavailableAdmin', 'Os sensores avançados estão ligados, mas só leem o processador com o DarkHub aberto como administrador. Feche o DarkHub e abra com "Executar como administrador".')
                      : t('monitor.temps.unavailableDesc2', 'O Windows não expõe a temperatura do processador nesta placa-mãe. Ative os sensores avançados abaixo e instale o driver PawnIO para ler o sensor de cada núcleo.')}
                  </p>
                </div>
              </div>
            )}

            {/* Primary readings */}
            <dl className="grid grid-cols-1 md:grid-cols-2 gap-px rounded-xl border border-zinc-800/80 bg-zinc-800/70 overflow-hidden">
              <div className="bg-zinc-950 px-4 py-4 flex items-end justify-between gap-4">
                <div className="min-w-0">
                  <dt className="flex items-center gap-1.5 text-[12px] text-zinc-500"><Cpu size={14} /> {t('monitor.temps.cpuPackage', 'CPU Package')}</dt>
                  <dd className="text-[11.5px] text-zinc-600 mt-1">{t('monitor.temps.cpuPackageDesc', 'Temperatura principal do processador')}</dd>
                </div>
                <dd className="text-right shrink-0">
                  <span className={`font-mono text-[28px] leading-none tabular-nums ${!cpuTempUnavailable ? getTempStyle(mainTemp).text : 'text-zinc-600'}`}>
                    {!cpuTempUnavailable ? <>{mainTemp.value.toFixed(1)}<span className="text-[14px] text-zinc-500">°C</span></> : '--'}
                  </span>
                  <div className="text-[11px] text-zinc-500 mt-1.5">
                    {mainTemp?.value != null ? <>{t('monitor.temps.source', 'Fonte')} <span className="font-mono text-zinc-400">{formatSource(mainTemp.source)}</span></> : t('monitor.hw.temps.unavailable', 'Indisponível')}
                  </div>
                </dd>
              </div>

              <div className="bg-zinc-950 px-4 py-4 flex items-end justify-between gap-4">
                <div className="min-w-0">
                  <dt className="flex items-center gap-1.5 text-[12px] text-zinc-500"><Monitor size={14} /> {t('monitor.temps.primaryGpu', 'GPU Primária')}</dt>
                  <dd className="text-[11.5px] text-zinc-600 mt-1 truncate">{primaryGpu?.name || t('monitor.hw.temps.gpu', 'Placa de Vídeo')}</dd>
                </div>
                <dd className="text-right shrink-0">
                  {gpuTempObj?.availability === 'available' ? (
                    <>
                      <span className={`font-mono text-[28px] leading-none tabular-nums ${gpuStyle.text}`}>
                        {gpuTempObj.value != null ? <>{gpuTempObj.value.toFixed(1)}<span className="text-[14px] text-zinc-500">°C</span></> : '--'}
                      </span>
                      <div className="text-[11px] text-zinc-500 mt-1.5">
                        {t('monitor.temps.source', 'Fonte')} <span className="font-mono text-zinc-400">{formatSource(gpuTempObj.source)}</span>
                      </div>
                    </>
                  ) : (
                    <>
                      <span className="block text-[13px] text-zinc-500">
                        {gpuTempObj?.availability === 'unsupported' ? t('monitor.hw.temps.noSensor', 'Sem sensor') : t('monitor.hw.temps.unavailable', 'Indisponível')}
                      </span>
                      <div className="text-[11px] text-zinc-500 mt-1">{t('monitor.temps.gpuNoSensor', 'Ative os sensores avançados')}</div>
                    </>
                  )}
                </dd>
              </div>
            </dl>

            <AdvancedSensorsPanel values={metrics?.temps?.values} gpuProbe={gpuProbe} />

            {/* Probe list categorized */}
            {probes.length === 0 ? (
              <p className="text-[12.5px] text-zinc-500">{t('monitor.hw.temps.noProbes', 'Nenhuma sonda de temperatura reportada ainda.')}</p>
            ) : (
              <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
                {Object.entries(categoriesGroup).map(([key, cat]) => {
                  if (cat.items.length === 0) return null;
                  const Icon = cat.icon;
                  return (
                    <section key={key} className="dh-card overflow-hidden">
                      <div className="flex items-center gap-2 px-4 h-10 border-b border-zinc-800/80">
                        <Icon size={14} className="text-zinc-500" />
                        <h3 className="dh-section-title">{cat.title}</h3>
                        <span className="dh-tag ml-auto">{cat.items.length}</span>
                      </div>

                      <ul className="max-h-[300px] overflow-y-auto custom-scrollbar divide-y divide-zinc-800/80">
                        {cat.items.map((item: any, idx: number) => {
                          const tempObj = item.temperature;
                          const style = getTempStyle(tempObj);
                          const val = tempObj?.value;
                          const available = tempObj?.availability === 'available' && val != null;

                          return (
                            <li key={idx} className="px-4 py-2.5 hover:bg-zinc-900/60 transition-colors">
                              <div className="flex justify-between items-center gap-3">
                                <span className="text-[12.5px] text-zinc-200 truncate" title={item.name}>
                                  {item.name}
                                </span>
                                <div className="flex items-baseline gap-2 shrink-0">
                                  {available ? (
                                    <>
                                      <span className={`text-[11px] ${style.labelTone}`}>{style.label}</span>
                                      <span className={`font-mono text-[13px] tabular-nums ${style.text}`}>
                                        {val.toFixed(1)}<span className="text-zinc-500">°C</span>
                                      </span>
                                    </>
                                  ) : tempObj?.availability === 'loading' ? (
                                    <Skel className="h-3 w-12" />
                                  ) : tempObj?.availability === 'error' ? (
                                    <span className="text-[11.5px] text-red-400">{t('monitor.hw.error', 'Erro')}</span>
                                  ) : (
                                    <span className="text-[11.5px] text-zinc-600">{t('monitor.hw.temps.notAvailable', 'Não disponível')}</span>
                                  )}
                                </div>
                              </div>

                              {available && (
                                <div className="mt-1.5 w-full bg-zinc-800 h-[3px] rounded-full overflow-hidden">
                                  <div
                                    className={`h-full ${style.bar} transition-all duration-500 rounded-full`}
                                    style={{ width: `${Math.min(100, Math.max(5, (val / 100) * 100))}%` }}
                                  />
                                </div>
                              )}

                              <div className="flex justify-between gap-3 text-[10.5px] text-zinc-600 mt-1.5">
                                <span>
                                  {t('monitor.temps.quality', 'Qualidade')}: {tempObj?.quality === 'high' ? t('monitor.temps.high', 'Alta') : tempObj?.quality === 'medium' ? t('monitor.temps.medium', 'Média') : tempObj?.quality === 'low' ? t('monitor.temps.low', 'Baixa (zona ACPI, não o sensor do núcleo)') : t('monitor.temps.none', 'Nenhuma')}
                                </span>
                                <span className="font-mono truncate">{formatSource(tempObj?.source)}</span>
                              </div>
                            </li>
                          );
                        })}
                      </ul>
                    </section>
                  );
                })}
              </div>
            )}
          </div>
        );
      }

      case 'procs': {
        const topCpu = metrics?.procs?.values?.topCpu || [];
        const filteredCpu = topCpu.filter((p: any) => p.name.toLowerCase().includes(procSearch.toLowerCase()));

        return (
          <div className="space-y-4 animate-in">
            <input
              type="search"
              placeholder={t('monitor.procs.search', 'Buscar processo...')}
              value={procSearch}
              onChange={e => setProcSearch(e.target.value)}
              className="dh-input w-full"
            />

            <SectionBlock title={t('monitor.procs.topCpu', 'Top Processos (Por CPU)')} icon={Activity}>
              <div className="overflow-x-auto">
                <table className="w-full text-[12.5px] text-left">
                  <thead className="text-[11px] text-zinc-500 border-b border-zinc-800/80">
                    <tr>
                      <th className="px-4 h-8 font-normal">{t('monitor.procs.name', 'Nome')}</th>
                      <th className="px-4 h-8 font-normal text-right">{t('monitor.procs.pid', 'PID')}</th>
                      <th className="px-4 h-8 font-normal text-right">{t('monitor.procs.cpu', 'CPU %')}</th>
                      <th className="px-4 h-8 font-normal text-right">{t('monitor.procs.ram', 'RAM')}</th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-zinc-800/60">
                    {filteredCpu.map((p: any) => (
                      <tr key={p.pid} className="hover:bg-zinc-900/60">
                        <td className="px-4 py-2 text-zinc-200">{p.name}</td>
                        <td className="px-4 py-2 text-zinc-500 font-mono text-right">{p.pid}</td>
                        <td className={`px-4 py-2 font-mono text-right tabular-nums ${toneFor(p.cpu, 50, 85)}`}>{toFixedSafe(p.cpu, 1)}<span className="text-zinc-500">%</span></td>
                        <td className="px-4 py-2 text-zinc-300 font-mono text-right">{formatBytes(p.memRss)}</td>
                      </tr>
                    ))}
                    {filteredCpu.length === 0 && (procSearch ? (
                      <tr>
                        <td colSpan={4} className="px-4 py-6 text-center text-zinc-500">
                          {t('monitor.hw.procs.none', 'Nenhum processo correspondente encontrado.')}
                        </td>
                      </tr>
                    ) : Array.from({ length: 6 }).map((_, i) => (
                      <tr key={i} aria-hidden="true">
                        <td className="px-4 py-2.5"><Skel className="h-2.5 w-40" /></td>
                        <td className="px-4 py-2.5 text-right"><Skel className="h-2.5 w-10" /></td>
                        <td className="px-4 py-2.5 text-right"><Skel className="h-2.5 w-10" /></td>
                        <td className="px-4 py-2.5 text-right"><Skel className="h-2.5 w-14" /></td>
                      </tr>
                    )))}
                  </tbody>
                </table>
              </div>
            </SectionBlock>
          </div>
        );
      }

      case 'storage': {
        if (loadingMap['storage'] && !categories['storage']) return renderTabLoadingState();
        if (errorMap['storage']) return renderTabErrorState('storage');

        const list = categories.storage?.data || [];
        const io = metrics?.diskIo?.values || {};
        return (
          <div className="space-y-4 animate-in">
             <SectionBlock title={t('monitor.hw.storage.globalActivity', 'Atividade Global de Discos')} icon={Activity}>
              <PropertyRow label={t('monitor.hw.storage.directRead', 'Leitura Direta')} value={io.readBps?.value != null ? `${formatBytes(io.readBps.value)}/s` : '--'} />
              <PropertyRow label={t('monitor.hw.storage.directWrite', 'Escrita Direta')} value={io.writeBps?.value != null ? `${formatBytes(io.writeBps.value)}/s` : '--'} />
              <PropertyRow label={t('monitor.hw.storage.activeTime', 'Tempo ativo (como no Gerenciador de Tarefas)')} value={io.activity?.value != null ? `${io.activity.value}%` : '--'} />
            </SectionBlock>

            {list.map((d: any, idx: number) => (
              <SectionBlock key={idx} title={t('monitor.hw.storage.diskTitle', 'Disco: {name}').replace('{name}', String(d.name || d.device))} icon={HardDrive}>
                <PropertyRow label={t('monitor.hw.storage.typeInterface', 'Tipo / Interface')} value={`${d.type || 'N/A'} - ${d.interfaceType || 'N/A'}`} />
                <PropertyRow label={t('monitor.hw.storage.rawCapacity', 'Capacidade Bruta')} value={formatBytes(d.size)} />
                <PropertyRow label={t('monitor.hw.storage.smartStatus', 'Status SMART Global')} value={d.smartStatus || '--'} status={String(d.smartStatus || '').toLowerCase() === 'ok' ? 'OK' : undefined} />
                <PropertyRow label={t('monitor.hw.storage.wear', 'Desgaste Físico (Wear Level)')} value={d.wearLevel != null ? `${d.wearLevel}%` : 'N/A'} />
                <PropertyRow label={t('monitor.hw.storage.temp', 'Temperatura do Disco')} value={d.temperature != null ? `${d.temperature}°C` : '--'} />
              </SectionBlock>
            ))}
          </div>
        );
      }

      case 'monitors': {
         if (loadingMap['monitors'] && !categories['monitors']) return renderTabLoadingState();
         if (errorMap['monitors']) return renderTabErrorState('monitors');

         const list = categories.monitors?.data || [];
         return (
           <div className="space-y-4 animate-in">
             {list.map((m: any, idx: number) => (
               <SectionBlock key={idx} title={t('monitor.hw.displays.title', 'Monitor {n}: {name}').replace('{n}', String(idx+1)).replace('{name}', m.model || m.vendor || t('monitor.hw.unknown', 'Desconhecido'))} icon={Monitor}>
                 <PropertyRow label={t('monitor.hw.displays.primary', 'Principal')} value={m.main ? t('monitor.hw.yes', 'Sim') : t('monitor.hw.no', 'Não')} />
                 <PropertyRow label={t('monitor.hw.displays.nativeRes', 'Resolução Nativa')} value={`${m.resolutionx}x${m.resolutiony}`} />
                 <PropertyRow label={t('monitor.hw.displays.currentRes', 'Resolução Atual')} value={`${m.currentResX}x${m.currentResY}`} />
                 <PropertyRow label={t('monitor.hw.displays.refreshRate', 'Taxa de Atualização')} value={m.currentRefreshRate ? `${m.currentRefreshRate} Hz` : '--'} />
                 <PropertyRow label={t('monitor.hw.displays.connection', 'Conexão')} value={m.connection || '--'} />
               </SectionBlock>
             ))}
             {list.length === 0 && <p className="text-[12.5px] text-zinc-500 py-6">{t('monitor.hw.displays.none', 'Nenhum monitor detectado via systeminformation.')}</p>}
           </div>
         );
      }

      case 'mobo': {
        if (loadingMap['mobo'] && !categories['mobo']) return renderTabLoadingState();
        if (errorMap['mobo']) return renderTabErrorState('mobo');

        const d = (categories.mobo || categories.mainboard)?.data || {};
        return (
          <div className="space-y-4 animate-in">
            <SectionBlock title={t('monitor.hw.mobo.baseboard', 'Placa Principal (Baseboard)')} icon={LayoutTemplate}>
              <PropertyRow label={t('monitor.hw.manufacturer', 'Fabricante')} value={d.manufacturer || '--'} />
              <PropertyRow label={t('monitor.model', 'Modelo')} value={d.model || '--'} />
              <PropertyRow label={t('monitor.hw.mobo.revision', 'Revisão (Versão)')} value={d.version || '--'} />
              <PropertyRow label={t('monitor.hw.mobo.serial', 'Número de Série')} value={d.serial || '--'} />
            </SectionBlock>
            <SectionBlock title={t('monitor.hw.mobo.firmware', 'Firmware (BIOS/UEFI)')} icon={CpuIcon}>
              <PropertyRow label={t('monitor.hw.mobo.biosVendor', 'Fornecedor da BIOS')} value={d.biosVendor || '--'} />
              <PropertyRow label={t('monitor.hw.mobo.biosVersion', 'Versão da BIOS')} value={d.biosVersion || '--'} />
              <PropertyRow label={t('monitor.hw.mobo.releaseDate', 'Data de Lançamento')} value={d.biosReleaseDate || '--'} />
            </SectionBlock>
          </div>
        );
      }

      case 'network': {
        if (loadingMap['network'] && !categories['network']) return renderTabLoadingState();
        if (errorMap['network']) return renderTabErrorState('network');

        const rawList = categories.network?.data || [];
        const physicalList = rawList.filter((n: any) => !isVirtualNet(n));
        const displayList = filterVirtualNet ? physicalList : rawList;
        const hiddenCount = rawList.length - physicalList.length;
        const r = metrics?.network?.values || {};

        return (
          <div className="space-y-4 animate-in">
            <SectionBlock title={t('monitor.hw.net.traffic', 'Tráfego Consolidado')} icon={Activity}>
              <PropertyRow label={t('monitor.hw.net.download', 'Banda de Download')} value={r.rxBps?.value != null ? `${formatBytes(r.rxBps.value)}/s` : '--'} />
              <PropertyRow label={t('monitor.hw.net.upload', 'Banda de Upload')} value={r.txBps?.value != null ? `${formatBytes(r.txBps.value)}/s` : '--'} />
            </SectionBlock>

            {/* Filter Bar */}
            <div className="flex items-center justify-between gap-3 px-1">
              <div className="flex items-center gap-2">
                <Filter size={14} className="text-zinc-500" />
                <span className="text-[12.5px] text-zinc-300">
                  {t('monitor.network.filterLabel', 'Filtro de Adaptadores')}
                </span>
                {hiddenCount > 0 && filterVirtualNet && (
                  <span className="dh-tag">
                    {hiddenCount} {t('monitor.network.virtualHidden', 'virtuais ocultos')}
                  </span>
                )}
              </div>
              <label className="flex items-center gap-2 cursor-pointer text-[12.5px] text-zinc-400 hover:text-zinc-200">
                <input
                  type="checkbox"
                  checked={filterVirtualNet}
                  onChange={e => setFilterVirtualNet(e.target.checked)}
                />
                <span>{t('monitor.network.filterVirtual', 'Apenas Adaptadores Físicos')}</span>
              </label>
            </div>

            {displayList.map((n: any, idx: number) => {
              const isVirt = isVirtualNet(n);
              return (
                <SectionBlock key={idx} title={t('monitor.hw.net.adapterTitle', 'Adaptador: {name}').replace('{name}', String(n.ifaceName || n.iface))} icon={Wifi}>
                  <PropertyRow label={t('monitor.hw.net.classification', 'Classificação')} value={isVirt ? t('monitor.network.virtualTag', 'Virtual / VPN') : t('monitor.network.physicalTag', 'Físico')} />
                  <PropertyRow label={t('monitor.hw.net.linkStatus', 'Status da Camada (Link)')} value={n.operstate === 'down' ? t('monitor.hw.net.disconnected', 'Desconectado') : n.speed ? `${n.speed} Mbps` : '--'} status={n.operstate !== 'down' && n.speed ? 'OK' : undefined} />
                  <PropertyRow label={t('monitor.hw.net.adapterType', 'Tipo de Adaptador')} value={n.type || '--'} />
                  <PropertyRow label={t('monitor.hw.net.ipv4', 'Endereço IPv4')} value={n.ip4 || '--'} />
                  <PropertyRow label={t('monitor.hw.net.mac', 'Endereço MAC')} value={n.mac || '--'} />
                </SectionBlock>
              );
            })}
            {displayList.length === 0 && (
              <p className="text-[12.5px] text-zinc-500 py-6 text-center">
                {t('monitor.hw.net.none', 'Nenhum adaptador encontrado com os filtros atuais.')}
              </p>
            )}
          </div>
        );
      }

      case 'os': {
        if (loadingMap['os'] && !categories['os']) return renderTabLoadingState();
        if (errorMap['os']) return renderTabErrorState('os');

        const d = categories.os?.data || {};
        const win = d.windowsDetails || {};
        return (
          <div className="space-y-4 animate-in">
            <SectionBlock title={t('monitor.hw.os.systemCore', 'Núcleo do Sistema')} icon={FileDigit}>
              <PropertyRow label={t('monitor.hw.os.basePlatform', 'Plataforma Base')} value={`${d.platform || ''} (${d.arch || ''})`} />
              <PropertyRow label={t('monitor.distribution', 'Distribuição')} value={d.distro || '--'} />
              <PropertyRow label={t('monitor.hw.os.kernelRelease', 'Lançamento (Kernel/Core)')} value={d.release || '--'} />
            </SectionBlock>
            {Object.keys(win).length > 0 && (
              <SectionBlock title={t('monitor.hw.os.registryDetails', 'Detalhes do Registro do Windows')} icon={LayoutTemplate}>
                <PropertyRow label={t('monitor.hw.os.displayVersion', 'Versão de Exibição')} value={win.DisplayVersion || '--'} />
                <PropertyRow label={t('monitor.hw.os.mainBuild', 'Build Principal')} value={win.CurrentBuildNumber || d.build || '--'} />
                <PropertyRow label={t('monitor.hw.os.ubr', 'Revisão (UBR)')} value={win.UBR || '--'} />
              </SectionBlock>
            )}
          </div>
        );
      }

      case 'sensors': {
        const lhm = metrics?.temps?.values?.lhm;
        return (
          <div className="space-y-6 animate-in">
            <PowerPanel cpuLoad={metrics?.cpu?.values?.currentLoad?.value} />
            {lhm ? <LhmSensorTree lhm={lhm} /> : (
              <>
                <p className="dh-help max-w-[75ch]">{t('monitor.lhm.off', 'A lista completa (tensões, temperaturas, potência, clocks, uso, ventoinhas e SMART de cada componente) vem dos sensores avançados. Ative-os abaixo.')}</p>
                <AdvancedSensorsPanel values={metrics?.temps?.values} />
              </>
            )}
          </div>
        );
      }

      case 'history':
        return <SensorHistoryPanel />;

      case 'latency': {
        const r = metrics?.latency?.values || {};
        const drivers = r.drivers || [];
        const filteredDrivers = drivers.filter((d: any) =>
          (d.Name?.toLowerCase().includes(driverSearch.toLowerCase()) ||
           d.DisplayName?.toLowerCase().includes(driverSearch.toLowerCase()))
        );

        const dpcVal = r.dpcsQueued?.value;
        const intVal = r.interrupts?.value;

        let statusText = t('monitor.hw.lat.reading', 'Lendo sensores...');
        let statusColor = 'text-zinc-400 border-zinc-800/80';
        let statusBg = 'bg-zinc-900/40';
        let statusDesc = t('monitor.hw.lat.readingDesc', 'Aguardando a primeira leitura.');

        if (kernelPct != null) {
          if (kernelPct < 3) {
            statusText = t('monitor.hw.lat.excellent', 'Normal');
            statusColor = 'text-emerald-300 border-emerald-500/25';
            statusBg = 'bg-emerald-500/[0.04]';
            statusDesc = t('monitor.hw.lat.excellentDesc', 'Os drivers ocupam pouco tempo do processador. Não há sinal de drivers atrasando jogos ou áudio neste momento.');
          } else if (kernelPct < 8) {
            statusText = t('monitor.hw.lat.moderate', 'Acima do normal');
            statusColor = 'text-amber-300 border-amber-500/25';
            statusBg = 'bg-amber-500/[0.04]';
            statusDesc = t('monitor.hw.lat.moderateDesc', 'Os drivers estão ocupando mais tempo do que o comum. É esperado durante downloads rápidos, cópias grandes ou jogos pesados. Se continuar assim com o PC parado, algum driver merece atenção.');
          } else {
            statusText = t('monitor.hw.lat.high', 'Alto');
            statusColor = 'text-red-300 border-red-500/25';
            statusBg = 'bg-red-500/[0.04]';
            statusDesc = t('monitor.hw.lat.highDesc', 'Os drivers estão tomando tempo demais do processador, o que pode causar travadinhas em jogos e estalos no som. Atualize os drivers de rede, vídeo e áudio e teste sem os aparelhos USB que não usa.');
          }
        }

        return (
          <div className="space-y-4 animate-in">
            <div role="status" className={`px-4 py-3.5 rounded-xl border ${statusColor} ${statusBg} transition-colors duration-200`}>
              <div className="flex items-center justify-between gap-4">
                <div className="flex items-center gap-2 min-w-0">
                  <Clock size={15} className="shrink-0" />
                  <h2 className="dh-section-title">{t('monitor.hw.lat.kernelStatus', 'Tempo do processador em drivers (DPC + ISR)')}</h2>
                </div>
                <span className="font-mono text-[18px] leading-none text-zinc-50 tabular-nums shrink-0">
                  {kernelPct != null ? <>{kernelPct.toLocaleString(lang, { maximumFractionDigits: 2 })}<span className="text-[12px] text-zinc-500">%</span></> : metrics?.latency?.timestamp ? '--' : <Skel className="h-4 w-20" />}
                </span>
              </div>
              <p className="text-[12.5px] font-medium mt-2">{kernelPct == null && metrics?.latency?.timestamp ? t('monitor.hw.temps.unavailable', 'Indisponível') : statusText}</p>
              <p className="dh-help mt-1 max-w-[75ch]">{kernelPct == null && metrics?.latency?.timestamp ? t('monitor.hw.lat.noCounter', 'O Windows não devolveu os contadores de DPC e ISR neste PC.') : statusDesc}</p>
            </div>

            <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
              <SectionBlock title={t('monitor.hw.lat.dpcTelemetry', 'DPC')} icon={Activity}>
                <PropertyRow label={t('monitor.hw.lat.dpcQueued', 'DPCs por segundo')} value={dpcVal != null ? `${dpcVal.toLocaleString()} /s` : '--'} />
                <PropertyRow label={t('monitor.hw.lat.dpcTime', 'Tempo em DPC')} value={r.percentDpc?.value != null ? `${r.percentDpc.value}%` : '--'} />
                {dpcHistory.length > 1 && (
                  <div className="px-4 pt-3 pb-3 border-t border-zinc-800/80">
                    <p className="text-[11px] text-zinc-500 mb-2">{t('monitor.hw.lat.history', 'DPCs por segundo nos últimos 60 s')}</p>
                    <div className="h-14 flex items-end">
                      <Sparkline data={dpcHistory} min={0} max={Math.max(1000, ...dpcHistory)} color="var(--color-blue-400)" strokeWidth={1.25} />
                    </div>
                  </div>
                )}
              </SectionBlock>

              <SectionBlock title={t('monitor.hw.lat.isrTelemetry', 'Interrupções (ISR)')} icon={Cpu}>
                <PropertyRow label={t('monitor.hw.lat.hwInterrupts', 'Interrupções de Hardware')} value={intVal != null ? `${intVal.toLocaleString()} /s` : '--'} />
                <PropertyRow label={t('monitor.hw.lat.isrTime', 'Tempo em ISR')} value={r.percentInt?.value != null ? `${r.percentInt.value}%` : '--'} />
              </SectionBlock>
            </div>

            <SectionBlock title={t('monitor.hw.lat.drivers', 'Drivers de Kernel Ativos ({shown} / {total})').replace('{shown}', String(filteredDrivers.length)).replace('{total}', String(drivers.length))} icon={List}>
              <div className="px-4 py-3">
                <input
                  type="search"
                  placeholder={t('monitor.hw.lat.driverSearch', 'Pesquisar por driver (ex: amdkmdag, nvlddmkm)...')}
                  value={driverSearch}
                  onChange={(e) => setDriverSearch(e.target.value)}
                  className="dh-input w-full"
                />
              </div>
              <div className="max-h-80 overflow-y-auto custom-scrollbar border-t border-zinc-800/80">
                <table className="w-full text-left border-collapse text-[12px]">
                  <thead>
                    <tr className="border-b border-zinc-800/80 bg-zinc-900 text-[11px] text-zinc-500 sticky top-0">
                      <th className="px-4 h-8 font-normal">{t('monitor.procs.name', 'Nome')}</th>
                      <th className="px-4 h-8 font-normal">{t('monitor.hw.lat.colDisplayName', 'Descrição (Display Name)')}</th>
                      <th className="px-4 h-8 font-normal">{t('monitor.hw.lat.colPath', 'Caminho (.sys)')}</th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-zinc-800/60">
                    {filteredDrivers.map((d: any, idx: number) => (
                      <tr key={idx} className="hover:bg-zinc-900/60 transition-colors">
                        <td className="px-4 py-2 font-mono text-zinc-100">{d.Name}</td>
                        <td className="px-4 py-2 text-zinc-400">{d.DisplayName || '--'}</td>
                        <td className="px-4 py-2 font-mono text-zinc-500 break-all">{d.PathName || '--'}</td>
                      </tr>
                    ))}
                    {filteredDrivers.length === 0 && (
                      <tr>
                        <td colSpan={3} className="px-4 py-6 text-center text-zinc-500">
                          {drivers.length === 0 && !driverSearch ? t('monitor.hw.lat.readingDrivers', 'Lendo drivers de kernel...') : t('monitor.hw.lat.noDrivers', 'Nenhum driver ativo correspondente.')}
                        </td>
                      </tr>
                    )}
                  </tbody>
                </table>
              </div>
            </SectionBlock>

            <div className="px-1 text-[12.5px] leading-relaxed space-y-2 text-zinc-400 max-w-[75ch]">
              <h3 className="dh-section-title">{t('monitor.hw.lat.whatTitle', 'O que é DPC e ISR?')}</h3>
              <p>
                {t('monitor.hw.lat.p1a', 'Quando um dispositivo físico (como placa de som, placa de rede ou placa de vídeo) precisa de atenção, ele envia uma ')}<strong>{t('monitor.hw.lat.p1b', 'Interrupção de Hardware (ISR)')}</strong>{t('monitor.hw.lat.p1c', ' para o processador, que pausa instantaneamente o que está fazendo para atendê-lo.')}
              </p>
              <p>
                {t('monitor.hw.lat.p2a', 'Como as ISRs devem ser curtíssimas, tarefas mais pesadas de processamento secundário são enfileiradas como ')}<strong>DPC (Deferred Procedure Call)</strong>{t('monitor.hw.lat.p2b', '. Se um driver mal programado demorar muito tempo para liberar o controle, a fila de DPCs se acumula, fazendo com que o processador demore para responder a outras tarefas. Isso gera latência perceptível nos jogos e estalos de som.')}
              </p>
              <p className="text-zinc-300">
                <strong className="font-medium text-zinc-100">{t('monitor.hw.lat.tipLabel', 'Dica:')}</strong> {t('monitor.hw.lat.tipBody', 'Em sistemas Windows normais, picos esporádicos são comuns. Mas se a taxa se mantiver muito alta constantemente, recomenda-se desinstalar drivers de rede antigos, atualizar o driver da GPU utilizando ferramentas de instalação limpa (DDU) ou atualizar a BIOS da placa-mãe.')}
              </p>
            </div>
          </div>
        );
      }
    }
  };

  return (
    <div className="h-[calc(100vh-6rem)] flex flex-col relative">
      {/* Toast Alert Banner */}
      {toast && (
        <div role="status" className={`fixed bottom-6 right-6 z-50 flex items-center gap-2.5 max-w-sm px-3.5 py-2.5 rounded-lg border bg-zinc-900 dh-raised shadow-2xl animate-in slide-in-from-bottom-2 ${
          toast.type === 'error' ? 'border-red-500/40' : 'border-zinc-800'
        }`}>
          {toast.type === 'error' ? <AlertTriangle size={15} className="text-red-400 shrink-0" /> : <CheckCircle2 size={15} className={`${toast.type === 'success' ? 'text-emerald-400' : 'text-zinc-400'} shrink-0`} />}
          <span className={`text-[12.5px] ${toast.type === 'error' ? 'text-red-200' : 'text-zinc-200'}`}>{toast.message}</span>
        </div>
      )}

      <PageHeader
        title={
          <span className="inline-flex items-center gap-2">
            {t('monitor.title', 'Monitor de Sistema')}
            <HelpTip
              title={t('monitor.helpTitle', 'Monitor de Sistema')}
              description={t('monitor.helpDesc', 'Uso, temperaturas, clocks e consumo vêm dos contadores do Windows, do driver da placa de vídeo e dos sensores avançados (LibreHardwareMonitor). O que o hardware não informa aparece como "--", nunca como zero.')}
              sections={[]}
              buttonLabel={t('monitor.hw.gotIt', 'Entendi')}
            />
          </span>
        }
        subtitle={t('monitor.subtitle', 'Sensores, peças e processos deste PC em tempo real.')}
        actions={(
          <button type="button" className="dh-btn dh-btn-sm" onClick={() => void window.darkhub?.overlay?.show({})} title={t('monitor.overlayHelp', 'Mostra estes sensores por cima do jogo (Ctrl+Shift+F9)')}>
            <Layers size={14} />{t('monitor.overlay', 'Mostrar no jogo')}
          </button>
        )}
      />

      <div className="flex flex-col md:flex-row gap-6 flex-1 min-h-0">
        {renderTabs()}

        <div className="flex-1 min-w-0 overflow-y-auto pr-1 custom-scrollbar">
          {renderContent()}
        </div>
      </div>
    </div>
  );
};

export default SystemMonitor;
