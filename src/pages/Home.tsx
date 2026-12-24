import React, { useState, useEffect } from 'react';
import { visibleInterval } from '../utils/visibleInterval';
import {
  Zap, Activity, Gamepad2, Cpu, ArrowRight, Monitor, Flame, Play,
  Network, Wrench, ChevronRight, Sparkles, Loader2, AlertTriangle, Layers, LibraryBig
} from '../components/icons';
import EclipseGauge from '../components/ui/EclipseGauge';
import { useI18n } from '../i18n/I18nProvider';

interface HomeProps {
  onNavigate: (page: string) => void;
}

export const Home: React.FC<HomeProps> = ({ onNavigate }) => {
  const { t } = useI18n();
  const [sysSummary, setSysSummary] = useState<{
    cpu: string;
    ram: string;
    totalGb: string;
    freeGb: string;
    os: string;
    cores: number;
  } | null>(null);
  const [pgeBusy, setPgeBusy] = useState(false);
  const [pgeMessage, setPgeMessage] = useState<string | null>(null);
  const [genericGpu, setGenericGpu] = useState<string | null>(null);

  useEffect(() => {
    const fetchInfo = async () => {
      if (window.darkhub?.system?.getInfo) {
        try {
          const info = await window.darkhub.system.getInfo();
          if (info) {
            const totalGb = info.memory?.totalGb || (info.memory?.total ? (info.memory.total / (1024 ** 3)).toFixed(1) : '-');
            const freeGb = info.memory?.freeGb || (info.memory?.free ? (info.memory.free / (1024 ** 3)).toFixed(1) : '-');
            const cpuName = (info.cpu?.name || info.cpu?.brand || info.cpu?.model || '-').trim();
            // Windows 11 = build 22000 or newer (any channel); architecture from the OS, not assumed
            const build = Number(String(info.os?.release || '').split('.')[2] || 0);
            const osName = info.os?.platform === 'win32' ? `Windows ${build >= 22000 ? '11' : '10'} ${info.os?.arch || ''}`.trim() : info.os?.platform || 'Windows';
            setSysSummary({
              cpu: cpuName,
              ram: t('home.ramFree', '{free} GB livre de {total} GB').replace('{free}', String(freeGb)).replace('{total}', String(totalGb)),
              totalGb,
              freeGb,
              os: osName,
              cores: info.cpu?.cores || 0
            });
          }
        } catch {}
      }
    };
    fetchInfo();
    return visibleInterval(fetchInfo, 10000);
  }, []);

  // GPU on Windows' generic driver (common right after a DarkOS install): tell the user where to fix it.
  // Detected once per session; the Driver Center does the real work.
  useEffect(() => {
    let alive = true;
    const cached = sessionStorage.getItem('dh.genericGpu');
    if (cached !== null) { setGenericGpu(cached || null); return; }
    window.darkhub?.driver?.detect?.().then((r) => {
      const g = r?.ok ? r.adapters?.find((a) => a.genericDriver) : undefined;
      const label = g ? ({ nvidia: 'NVIDIA', amd: 'AMD', intel: 'Intel' } as Record<string, string>)[g.vendor] ?? g.vendor : '';
      try { sessionStorage.setItem('dh.genericGpu', label); } catch {}
      if (alive) setGenericGpu(label || null);
    }).catch(() => {});
    return () => { alive = false; };
  }, []);

  const handleLaunchPGE = async (e: React.MouseEvent) => {
    e.stopPropagation();
    setPgeBusy(true);
    setPgeMessage(null);
    try {
      const res = await window.darkhub?.pge?.openPortable?.();
      if (res?.ok) {
        setPgeMessage(t('pge.launched', 'Launcher iniciado'));
      } else {
        setPgeMessage(res?.error ?? t('pge.errorLaunch', 'Erro ao iniciar'));
      }
    } catch (e: any) {
      setPgeMessage(e?.message ?? t('pge.errorOpen', 'Erro ao abrir'));
    } finally {
      setPgeBusy(false);
      setTimeout(() => setPgeMessage(null), 3500);
    }
  };

  // Live memory in use (same number as Task Manager), the bar and the figure show the same thing.
  const [mem, setMem] = useState<{ total: number; used: number } | null>(null);
  useEffect(() => {
    let alive = true;
    const read = () => window.darkhub?.system?.getMemory?.().then((m) => { if (alive && m?.ok) setMem(m); }).catch(() => {});
    read();
    const stop = visibleInterval(read, 3000);
    return () => { alive = false; stop(); };
  }, []);
  const usedPct = mem && mem.total > 0 ? Math.min(100, Math.max(0, Math.round((mem.used / mem.total) * 100))) : null;
  const gb = (b: number) => (b / 1024 ** 3).toFixed(1);

  const tools: { id: string; icon: React.ComponentType<{ size?: number; className?: string }>; title: string; desc: string; action: string; tag: string }[] = [
    { id: 'darkpacer', icon: Activity, title: t('nav.darkpacer', 'DarkPacer (FPS Lock)'), desc: t('home.darkpacerDesc', 'Frame rate limiter and 1% Low stabilization with microsecond precision via VMT Hooking.'), action: t('home.configPacing', 'Configure Pacing'), tag: 'DXGI' },
    { id: 'dlss5', icon: Sparkles, title: t('home.dlss5Title', 'DLSS Manager'), desc: t('home.dlss5Desc', 'DLSS de cada jogo na versão mais nova da NVIDIA e DLSS 5 neural rendering pelo DLSS 5 Autopilot.'), action: t('home.openDlss5', 'Abrir DLSS Manager'), tag: 'DLSS 5' },
    { id: 'optiscaler', icon: Cpu, title: t('nav.optiscaler', 'OptiScaler Manager'), desc: t('home.optiscalerDesc', 'Universal upscaling management, DLL injection and backup snapshots with 1-click restore.'), action: t('home.manageGames', 'Manage Games'), tag: 'DLSS · FSR · XeSS' },
    { id: 'setuphub', icon: Wrench, title: t('nav.setuphub', 'Post-Install Hub'), desc: t('home.setupHubDesc', 'Bulk installer with DDU, partitioners, benchmarks, Sysinternals and VC++ runtime packages.'), action: t('home.accessCatalog', 'Access Catalog'), tag: 'winget' }
  ];

  const shortcuts = [
    { id: 'ultra-latency', icon: Flame, title: t('nav.ultralatency', 'Ultra Low Latency'), desc: t('home.ultraLatencyDesc', 'Timer Resolution & Kernel') },
    { id: 'library', icon: LibraryBig, title: t('nav.library', 'Library'), desc: t('home.libraryDesc', 'Seus jogos em um só lugar') },
    { id: 'networktools', icon: Network, title: t('home.networkDiagnostics', 'Network Diagnostics'), desc: t('home.networkDiagnosticsDesc', 'Ping, DNS & Cloudflare Test') },
    { id: 'overlay', icon: Layers, title: t('nav.overlay', 'In-game overlay'), desc: t('home.overlayDesc', 'FPS, 1% low, sensors · Ctrl+Shift+F9') }
  ];

  return (
    <div className="w-full max-w-6xl mx-auto space-y-8">
      {/* Hero: the one main action, and the brand mark working as the memory dial */}
      <header className="flex flex-col-reverse sm:flex-row sm:items-center justify-between gap-8 pt-2">
        <div className="min-w-0">
          <h1 className="text-[34px] leading-[1.1] font-semibold tracking-[-0.02em] text-zinc-50">{t('home.title', 'Home Dashboard')}</h1>
          <p className="mt-3 text-[14px] leading-relaxed text-zinc-400 max-w-[52ch]">{t('home.subtitle', 'Control Center, Kernel Optimization & Frame Pacing')}</p>
          <div className="mt-6 flex flex-wrap items-center gap-2">
            <button type="button" onClick={() => onNavigate('optimizer')} className="dh-btn dh-btn-primary group">
              <Zap size={15} />{t('home.openTweaks', 'Open Tweaks')}
            </button>
            <button type="button" onClick={() => onNavigate('monitor')} className="dh-btn"><Monitor size={15} />{t('home.hardwareMonitor', 'Hardware Monitor')}</button>
          </div>
          <dl className="mt-7 flex flex-wrap gap-x-8 gap-y-3 text-[12.5px]">
            <div className="min-w-0">
              <dt className="text-[11.5px] text-zinc-500">{t('home.processor', 'Processador')}</dt>
              <dd className="mt-0.5 text-zinc-200" title={sysSummary?.cpu}>
                {sysSummary ? <>{sysSummary.cpu.split(' @')[0]}{sysSummary.cores ? <span className="text-zinc-500"> · {t('home.threads', '{n} threads').replace('{n}', String(sysSummary.cores))}</span> : null}</> : <span className="inline-block h-3 w-32 rounded bg-zinc-800 align-middle" />}
              </dd>
            </div>
            <div className="min-w-0">
              <dt className="text-[11.5px] text-zinc-500">{t('home.system', 'Sistema')}</dt>
              <dd className="mt-0.5 text-zinc-200">{sysSummary ? sysSummary.os : <span className="inline-block h-3 w-24 rounded bg-zinc-800 align-middle" />}</dd>
            </div>
          </dl>
        </div>
        <EclipseGauge value={usedPct} label={t('home.memoryUsed', 'Memória em uso')} size={212}>
          <span className="text-[11.5px] text-zinc-500">{t('home.memoryUsed', 'Memória em uso')}</span>
          <span className="mt-0.5 font-display text-[34px] leading-none font-semibold tracking-[-0.03em] tabular-nums text-zinc-50">{usedPct == null ? '--' : usedPct}<span className="text-[17px] text-zinc-500">%</span></span>
          {mem ? <span className="mt-1.5 font-mono text-[11.5px] text-zinc-400">{gb(mem.used)} / {gb(mem.total)} GB</span> : null}
        </EclipseGauge>
      </header>

      {genericGpu ? (
        <div role="alert" className="flex items-center gap-3 rounded-xl border border-amber-300/30 bg-amber-300/[0.04] px-4 py-3">
          <AlertTriangle size={16} className="text-amber-300 shrink-0" />
          <p className="flex-1 min-w-0 text-[12.5px] text-zinc-200">
            {t('home.genericGpu', 'Sua placa {vendor} está usando o driver genérico da Microsoft. Jogos e vídeos ficam limitados até instalar o driver oficial.').replace('{vendor}', genericGpu)}
          </p>
          <button type="button" onClick={() => onNavigate('driver')} className="dh-btn dh-btn-primary dh-btn-sm shrink-0">
            {t('home.genericGpuCta', 'Resolver')}<ArrowRight size={13} />
          </button>
        </div>
      ) : null}

      <section className="grid grid-cols-1 sm:grid-cols-2 gap-3" aria-label={t('home.tools', 'Ferramentas')}>
        {tools.map(({ id, icon: Icon, title, desc, action, tag }) => (
          <button key={id} type="button" onClick={() => onNavigate(id)}
            className="group text-left dh-card hover:border-zinc-700 hover:bg-zinc-900 p-5 flex flex-col">
            <div className="flex items-center justify-between">
              <Icon size={18} className="text-zinc-400 group-hover:text-blue-300 transition-colors" />
              <span className="dh-tag">{tag}</span>
            </div>
            <h2 className="mt-3.5 text-[15.5px] font-semibold tracking-[-0.004em] text-zinc-100">{title}</h2>
            <p className="mt-1 text-[12.5px] leading-relaxed text-zinc-400 line-clamp-2">{desc}</p>
            <span className="mt-auto pt-3.5 inline-flex items-center gap-1 text-[12.5px] font-medium text-zinc-300 group-hover:text-blue-200 transition-colors">
              {action}
              <ChevronRight size={13} className="transition-transform duration-200 group-hover:translate-x-0.5" />
            </span>
          </button>
        ))}
      </section>

      {/* Shortcuts: one strip, not five cards */}
      <section aria-labelledby="home-shortcuts">
        <h2 id="home-shortcuts" className="text-[13px] font-medium text-zinc-400 mb-2.5">{t('home.quickUtilities', 'Quick Utilities')}</h2>
        <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-[1fr_1fr_1fr_1fr_1.3fr] rounded-xl border border-zinc-800/80 bg-zinc-900/30 divide-y sm:divide-y-0 lg:divide-x divide-zinc-800/80 overflow-hidden">
          {shortcuts.map(({ id, icon: Icon, title, desc }) => (
            <button
              key={id}
              type="button"
              onClick={() => onNavigate(id)}
              className="group flex items-center gap-3 px-4 py-3 text-left hover:bg-zinc-900/80 min-w-0"
            >
              <Icon size={16} className="shrink-0 text-zinc-500 group-hover:text-blue-300 transition-colors" />
              <span className="min-w-0">
                <span className="block text-[12.5px] font-medium text-zinc-200 truncate">{title}</span>
                <span className="block text-[11.5px] text-zinc-500 truncate">{desc}</span>
              </span>
            </button>
          ))}
          <div className="flex items-center gap-3 px-4 py-3 min-w-0">
            <Gamepad2 size={16} className="shrink-0 text-zinc-500" />
            <span className="min-w-0 flex-1">
              <span className="block text-[12.5px] font-medium text-zinc-200 truncate">PGE Portable</span>
              <span className="block text-[11.5px] text-zinc-500 truncate" role="status">
                {pgeMessage ?? t('home.pgeDesc', 'Lossless Scaling & ReSwitch')}
              </span>
            </span>
            <button
              type="button"
              onClick={handleLaunchPGE}
              disabled={pgeBusy}
              className="shrink-0 inline-flex items-center gap-1.5 h-7 px-2.5 rounded-md border border-zinc-700 text-[12px] text-zinc-200 hover:bg-zinc-800 disabled:opacity-50"
            >
              {pgeBusy ? <Loader2 size={12} className="animate-spin" /> : <Play size={11} />}
              {t('home.open', 'Abrir')}
            </button>
          </div>
        </div>
      </section>
    </div>
  );
};

export default Home;
