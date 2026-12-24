import React, { useState, useMemo, useEffect, useRef } from 'react';
import ExtensionFrame from '../components/ExtensionFrame';
import { textIn, useExtensions } from '../lib/extensions';
import {
  Shield, Cpu, Activity, HardDrive, ArrowDownUp, Gamepad2, Wrench,
  CheckCircle, AlertTriangle, Trash2, Loader2, Sparkles, RefreshCw, Layers,
  Clock, Monitor, Server
} from '../components/icons';
import { useI18n } from '../i18n/I18nProvider';
import PageHeader from '../components/ui/PageHeader';
import { useSystemMetrics } from '../hooks/useSystemMetrics';
import { useSecurityScore } from '../hooks/useSecurityScore';
import { useJunkScanner } from '../hooks/useJunkScanner';
import { activityText, timeAgo, useRecentActivity, ActivityType } from '../hooks/useRecentActivity';
import { numberOf, readSensor, type Reading as SensorReading } from '../utils/sensorReading';
import { Sparkline } from '../components/library/Sparkline';
import { useSensorHistory } from '../hooks/useSensorHistory';
import { useDialogA11y } from '../hooks/useDialogA11y';

const formatBytes = (bytes: number | null | undefined) => {
  if (bytes == null || isNaN(bytes)) return '0 B';
  if (bytes === 0) return '0 B';
  const k = 1024;
  const sizes = ['B', 'KB', 'MB', 'GB', 'TB'];
  const i = Math.floor(Math.log(bytes) / Math.log(k));
  return parseFloat((bytes / Math.pow(k, i)).toFixed(2)) + ' ' + sizes[i];
};

const activityIcon: Record<ActivityType, React.ReactNode> = {
  gameStarted: <Gamepad2 size={14} className="text-zinc-500" />,
  gameStopped: <Gamepad2 size={14} className="text-zinc-500" />,
  gameUpdated: <Gamepad2 size={14} className="text-zinc-500" />,
  bulkGamesImported: <Gamepad2 size={14} className="text-zinc-500" />,
  optimization: <Wrench size={14} className="text-zinc-500" />,
  security: <Shield size={14} className="text-zinc-500" />,
  junkClean: <Trash2 size={14} className="text-zinc-500" />,
  benchmark: <Activity size={14} className="text-zinc-500" />,
  system: <CheckCircle size={14} className="text-zinc-500" />,
};

// Skeleton block sized like the value it stands in for.
const Skel = ({ w = 'w-14', h = 'h-[18px]' }: { w?: string; h?: string }) => (
  <span aria-hidden="true" className={`inline-block ${h} ${w} rounded bg-zinc-800/80 animate-pulse align-middle`} />
);

// Renders a polled reading: skeleton while waiting, "--" when this PC has no such sensor, else value + dim unit.
const Reading = ({ value, unit, digits = 1, scale = 1, prefix = '', tone = 'text-zinc-50' }: { value: SensorReading; unit?: string; digits?: number; scale?: number; prefix?: string; tone?: string }) => {
  const { t } = useI18n();
  if (value === 'pending') return <Skel />;
  if (value === 'error') return <span className="text-[13px] text-red-400">{t('common.error', 'Erro')}</span>;
  if (value === 'unavailable') return <span className="text-zinc-600" title={t('dashboard.noSensor', 'Sensor indisponível neste PC')}>--</span>;
  return <span className={tone}>{prefix}{(value * scale).toFixed(digits)}{unit ? <span className="ml-0.5 text-[12px] text-zinc-500">{unit}</span> : null}</span>;
};

// One cell of the metric strip. Clickable cells keep their original behaviour (navigate / run action).
const MetricCell = ({ icon: Icon, label, hint, title, onClick, children, sub, aside }: {
  icon: React.ComponentType<{ size?: number; className?: string }>;
  label: string;
  hint?: string;
  title?: string;
  onClick?: (e?: any) => void;
  children: React.ReactNode;
  sub?: React.ReactNode;
  aside?: React.ReactNode;
}) => (
  // Not a role="button" wrapper: the cell may hold its own button (aside), and interactive controls must not nest.
  // A transparent full-cell button sits underneath the content; the aside sits above it and stays clickable.
  <div className="group relative min-w-0 bg-zinc-950 hover:bg-zinc-900/70 focus-within:bg-zinc-900/70 px-4 py-3 transition-colors">
    <button
      type="button"
      title={title}
      aria-label={title ? `${label}: ${title}` : label}
      onClick={onClick}
      className="absolute inset-0 w-full h-full cursor-pointer outline-none focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-blue-400/60"
    />
    <div className="relative pointer-events-none flex items-center justify-between gap-2 text-[11.5px] text-zinc-500">
      <span className="flex items-center gap-1.5 min-w-0">
        <Icon size={14} className="shrink-0 text-zinc-500 group-hover:text-blue-300 transition-colors" />
        <span className="truncate">{label}</span>
      </span>
      {aside ? <span className="pointer-events-auto relative z-10">{aside}</span> : (hint ? (
        <span className="shrink-0 text-[11px] text-blue-300 opacity-0 group-hover:opacity-100 group-focus-within:opacity-100 transition-opacity">{hint}</span>
      ) : null)}
    </div>
    <div className="relative pointer-events-none mt-2 font-mono text-[20px] leading-none tabular-nums whitespace-nowrap">{children}</div>
    <div className="relative pointer-events-none mt-2 h-4 text-[11px] text-zinc-500 font-mono truncate">{sub}</div>
  </div>
);

interface DashboardProps {
  onNavigate?: (page: string) => void;
}

const Dashboard: React.FC<DashboardProps> = ({ onNavigate }) => {
  const { t } = useI18n();
  const metrics = useSystemMetrics();
  const { securityScore, securityChecks, loading: securityLoading } = useSecurityScore();
  const { junk, loading: junkLoading, refresh: refreshJunk } = useJunkScanner() as any;
  const { activities, push: addActivity } = useRecentActivity() as any;
  const [securityOpen, setSecurityOpen] = useState(false);
  const securityDialogRef = useRef<HTMLDivElement>(null);
  useDialogA11y(securityDialogRef, securityOpen, () => setSecurityOpen(false));
  const [isCleaningJunk, setIsCleaningJunk] = useState(false);
  const [isOptimizingRam, setIsOptimizingRam] = useState(false);
  const [cleanFeedback, setCleanFeedback] = useState<string | null>(null);
  const [quickActionBusy, setQuickActionBusy] = useState<string | null>(null);
  const [timerInfo, setTimerInfo] = useState<{ current_ms?: number; locked?: boolean } | null>(null);
  const [cpuTopology, setCpuTopology] = useState<any>(null);

  useEffect(() => {
    (window.darkhub?.latency as any)?.queryTimer?.().then((res: any) => {
      if (res?.ok && res?.data) setTimerInfo(res.data);
    }).catch(() => {});

    (window.darkhub?.latency as any)?.getCpuTopology?.().then((res: any) => {
      if (res?.ok && res?.data) setCpuTopology(res.data);
    }).catch(() => {});
  }, []);

  const cpuLoad = readSensor(metrics?.cpu, metrics?.cpu?.values?.currentLoad?.value);
  const cpuVal = numberOf(cpuLoad);

  const mem = metrics?.ram?.values;
  const memUsage = readSensor(metrics?.ram, mem?.total?.value > 0 ? mem.percent?.value : null);
  const memPct = numberOf(memUsage);

  const disks = metrics?.storage?.values?.disks;
  const primaryDisk = Array.isArray(disks)
    ? disks.find((d: any) => String(d?.mount ?? '').toLowerCase().startsWith('c:')) ?? disks[0]
    : null;
  const diskUse = numberOf(readSensor(metrics?.storage, primaryDisk?.use));

  const io = metrics?.diskIo?.values;
  const diskReadBps = numberOf(readSensor(metrics?.diskIo, io?.readBps?.value));
  const diskWriteBps = numberOf(readSensor(metrics?.diskIo, io?.writeBps?.value));
  // Only the real active-time counter; no estimate from throughput when it is missing.
  const rawActivity = readSensor(metrics?.diskIo, io?.activity?.value);
  const diskActivity = typeof rawActivity === 'number' ? Math.max(0, Math.min(100, rawActivity)) : rawActivity;
  const diskActivityVal = numberOf(diskActivity);

  const rxBps = readSensor(metrics?.network, metrics?.network?.values?.rxBps?.value);
  const txBps = numberOf(readSensor(metrics?.network, metrics?.network?.values?.txBps?.value));

  const { isHealthy, healthFactors } = useMemo(() => {
    const factors: string[] = [];
    let healthy = true;

    if (cpuVal != null && cpuVal >= 85) { healthy = false; factors.push(`CPU ${cpuVal.toFixed(0)}%`); }
    if (memPct != null && memPct >= 90) { healthy = false; factors.push(`RAM ${memPct.toFixed(0)}%`); }
    if (diskActivityVal != null && diskActivityVal >= 95) { healthy = false; factors.push(`${t('dashboard.health.disk', 'Disco')} ${diskActivityVal.toFixed(0)}%`); }

    if (diskUse != null && diskUse >= 90) { healthy = false; factors.push(t('dashboard.health.diskFull', 'C: cheio {n}%').replace('{n}', diskUse.toFixed(0))); }

    const errorCount = [metrics?.cpu?.status, metrics?.ram?.status, metrics?.storage?.status, metrics?.network?.status]
      .filter(s => s === 'Error').length;
    if (errorCount >= 3) { factors.push(t('dashboard.statusOffline', 'Sensores offline')); }
    // The red security score must not sit next to a green "Optimal".
    if (securityScore != null && securityScore < 50) { healthy = false; factors.push(`${t('dashboard.securityShort', 'Segurança')} ${securityScore}/100`); }

    return { isHealthy: healthy, healthFactors: factors };
  }, [cpuVal, memPct, diskActivityVal, diskUse, metrics, securityScore, t]);

  const junkText = useMemo(() => {
    if (junk?.ok && typeof junk?.bytes === 'number') {
      return `${junk?.truncated ? '≥ ' : ''}${formatBytes(junk.bytes)}`;
    }
    return '--';
  }, [junk]);

  const gpuLoad = readSensor(metrics?.gpu, metrics?.gpu?.values?.gpus?.[0]?.utilization?.value);
  const gpuLoadVal = numberOf(gpuLoad);

  const gpuName = useMemo(() => {
    return metrics?.gpu?.values?.gpus?.[0]?.name || 'GPU';
  }, [metrics?.gpu]);

  const gpuTemp = useMemo(() => {
    // GPU temperature only (temps.main is the CPU): the GPU probe already merges nvidia-smi and the advanced sensors.
    const probe = metrics?.temps?.values?.probes?.find((p: any) => p.category === 'gpu')?.temperature;
    const v = probe?.value ?? metrics?.gpu?.values?.gpus?.[0]?.temperature?.value;
    return v != null && Number.isFinite(Number(v)) ? Number(v).toFixed(0) : null;
  }, [metrics?.temps, metrics?.gpu]);

  const dpcRate = readSensor(metrics?.latency, metrics?.latency?.values?.dpcsQueued?.value);
  const dpcVal = numberOf(dpcRate);

  const cpuLoadHistory = useSensorHistory(cpuVal, 40, metrics);
  const memPctHistory = useSensorHistory(memPct, 40, metrics);
  const gpuLoadHistory = useSensorHistory(gpuLoadVal, 40, metrics);
  const dpcHistory = useSensorHistory(dpcVal, 40, metrics);

  const handleOptimizeRam = async (e?: React.MouseEvent) => {
    if (e) e.stopPropagation();
    if (isOptimizingRam) return;
    setIsOptimizingRam(true);
    setCleanFeedback(t('dashboard.ram.running', 'Liberando memória RAM...'));
    try {
      if (window.darkhub?.optimizer?.applyTweak) {
        const res = await window.darkhub.optimizer.applyTweak('optimize-ram');
        if (res?.ok) {
          const mbFreed = res?.freedBytes ? Math.round(res.freedBytes / (1024 * 1024)) : 0;
          setCleanFeedback(mbFreed > 0
            ? t('dashboard.ram.done', 'Memória RAM liberada: {n} MB.').replace('{n}', String(mbFreed))
            : t('dashboard.ram.nothing', 'Não havia RAM para liberar. O Windows já gerencia a memória.'));
          addActivity?.({
            type: 'optimization',
            label: t('dashboard.ram.activity', 'Liberação de memória RAM'),
            sublabel: t('dashboard.ram.freed', '{n} MB liberados (medido)').replace('{n}', String(mbFreed))
          });
        } else {
          setCleanFeedback(res?.error ?? t('dashboard.ram.fail', 'Não foi possível liberar RAM.'));
        }
      }
    } catch (err: any) {
      setCleanFeedback(err?.message ?? t('dashboard.ram.fail', 'Não foi possível liberar RAM.'));
    } finally {
      setIsOptimizingRam(false);
      setTimeout(() => setCleanFeedback(null), 4000);
    }
  };

  const handleCleanJunk = async (e?: React.MouseEvent) => {
    if (e) e.stopPropagation();
    if (isCleaningJunk) return;
    setIsCleaningJunk(true);
    setCleanFeedback(t('dashboard.clean.running', 'Limpando arquivos temporários e cache...'));
    try {
      if (window.darkhub?.optimizer?.applyTweak) {
        const res = await window.darkhub.optimizer.applyTweak('clean-temp');
        if (res?.ok) {
          const removed = Number(res.processedItems ?? 0);
          const freed = formatBytes(Number(res.freedBytes ?? 0));
          const skipped = Number(res.lockedFiles ?? 0);
          let text = removed > 0
            ? t('dashboard.cleanDone', '{n} arquivo(s) removido(s), {size} liberados.').replace('{n}', String(removed)).replace('{size}', freed)
            : t('dashboard.cleanNothing', 'Nada para remover: as pastas temporárias já estavam limpas.');
          if (skipped > 0) text += ' ' + t('dashboard.cleanSkipped', '{n} em uso ou protegido(s) pelo Windows ficaram.').replace('{n}', String(skipped));
          setCleanFeedback(text);
          addActivity?.({
            type: 'junkClean',
            label: t('dashboard.cleanActivity', 'Limpeza de arquivos temporários'),
            sublabel: `${removed} · ${freed}`
          });
          refreshJunk?.(true);
        } else {
          setCleanFeedback(res?.error ?? t('dashboard.clean.fail', 'A limpeza falhou.'));
        }
      }
    } catch (err: any) {
      setCleanFeedback(err?.message ?? t('dashboard.clean.fail', 'A limpeza falhou.'));
    } finally {
      setIsCleaningJunk(false);
      setTimeout(() => setCleanFeedback(null), 4000);
    }
  };

  const handleCreateRestorePoint = async () => {
    setQuickActionBusy('restore');
    try {
      const res = await window.darkhub?.optimizer?.createRestorePoint?.();
      if (res?.ok) {
        setCleanFeedback(t('dashboard.restore.done', 'Ponto de restauração criado.'));
        addActivity?.({
          type: 'system',
          label: t('dashboard.restore.done', 'Ponto de restauração criado.').replace(/\.$/, ''),
          sublabel: t('dashboard.restore.sub', 'Proteção do sistema')
        });
      } else {
        setCleanFeedback(res?.error ?? t('dashboard.restore.fail', 'Não foi possível criar o ponto de restauração.'));
      }
    } catch (e: any) {
      setCleanFeedback(e?.message ?? t('dashboard.restore.fail', 'Não foi possível criar o ponto de restauração.'));
    } finally {
      setQuickActionBusy(null);
      setTimeout(() => setCleanFeedback(null), 4000);
    }
  };

  const handleRepairWindows = async () => {
    setQuickActionBusy('repair');
    try {
      if (window.darkhub?.optimizer?.applyTweak) {
        const res = await window.darkhub.optimizer.applyTweak('repair-windows');
        if (!res?.ok) { setCleanFeedback(res?.error ?? t('dashboard.repairFail', 'O reparo não foi iniciado.')); return; }
        setCleanFeedback(t('dashboard.repair.started', 'Reparo SFC/DISM iniciado em uma nova janela.'));
        addActivity?.({
          type: 'optimization',
          label: t('dashboard.repair.activity', 'Reparo do Windows (SFC / DISM)'),
          sublabel: t('dashboard.repair.sub', 'Verificação de integridade')
        });
      }
    } catch (e: any) {
      setCleanFeedback(e?.message ?? t('dashboard.repairFail', 'O reparo não foi iniciado.'));
    } finally {
      setQuickActionBusy(null);
      setTimeout(() => setCleanFeedback(null), 4000);
    }
  };

  const handleResolveSecurity = (checkId: string) => {
    setSecurityOpen(false);
    if (checkId === 'firewall' || checkId === 'uac') {
      if (onNavigate) onNavigate('optimizer');
    } else if (checkId.toLowerCase().includes('defender')) {
      if (onNavigate) onNavigate('security');
    } else {
      if (onNavigate) onNavigate('security');
    }
  };

  const handleOpenWindowsSecurity = () => {
    try {
      if (window.darkhub?.shell?.openExternal) {
        window.darkhub.shell.openExternal('windowsdefender:');
      }
    } catch {}
  };

  // Header status reflects the real sensor state: waiting, offline, attention or normal (never green by default).
  const sensorStatuses = [metrics?.cpu?.status, metrics?.ram?.status, metrics?.storage?.status, metrics?.network?.status];
  const sensorsOffline = sensorStatuses.filter(s => s === 'Error').length >= 3;
  const sensorsReady = sensorStatuses.some(s => s === 'OK');
  const statusKind: 'pending' | 'offline' | 'ok' | 'warn' = sensorsOffline
    ? 'offline'
    : !sensorsReady ? 'pending' : isHealthy ? 'ok' : 'warn';
  const statusLabel = statusKind === 'pending'
    ? t('dashboard.statusReading', 'Lendo sensores')
    : statusKind === 'offline'
      ? t('dashboard.statusOffline', 'Sensores offline')
      : statusKind === 'ok'
        ? t('dashboard.statusOptimal')
        : healthFactors.length > 0 ? healthFactors.join(', ') : t('dashboard.statusHighLoad');
  const statusDot = statusKind === 'ok' ? 'bg-emerald-400' : statusKind === 'warn' ? 'bg-amber-400' : statusKind === 'offline' ? 'bg-red-400' : 'bg-zinc-600';

  const cpuTone = cpuVal != null && cpuVal >= 85 ? 'text-amber-300' : 'text-zinc-50';
  const memTone = memPct != null && memPct >= 90 ? 'text-red-300' : memPct != null && memPct >= 80 ? 'text-amber-300' : 'text-zinc-50';
  const diskTone = diskActivityVal != null && diskActivityVal >= 95 ? 'text-amber-300' : 'text-zinc-50';
  const scoreTone = securityScore == null ? 'text-zinc-50' : securityScore < 50 ? 'text-red-300' : securityScore < 80 ? 'text-amber-300' : 'text-zinc-50';
  const glacier = 'var(--color-blue-400)';

  const telemetry = [
    {
      key: 'cpu', icon: Cpu, label: 'CPU Core Load', onClick: () => onNavigate && onNavigate('monitor'),
      reading: cpuLoad,
      value: cpuVal != null ? <span className={cpuTone}>{cpuVal.toFixed(1)}<span className="text-zinc-500">%</span></span> : null,
      chart: <Sparkline data={cpuLoadHistory} min={0} max={100} color={glacier} height={32} strokeWidth={1.25} />
    },
    {
      key: 'gpu', icon: Monitor, label: gpuName || 'GPU 3D Engine', onClick: () => onNavigate && onNavigate('monitor'),
      reading: gpuLoad,
      value: gpuLoadVal != null
        ? <span>{gpuLoadVal.toFixed(1)}<span className="text-zinc-500">%</span>{gpuTemp ? <span className="ml-1.5 text-zinc-500">{gpuTemp}°C</span> : null}</span>
        : null,
      chart: <Sparkline data={gpuLoadHistory} min={0} max={100} color={glacier} height={32} strokeWidth={1.25} />
    },
    {
      key: 'ram', icon: Server, label: t('dashboard.ramInUse', 'RAM em uso'), onClick: handleOptimizeRam, title: t('dashboard.cell.ramFlushTitle', 'Clique para flush imediato de RAM'),
      reading: memUsage,
      value: memPct != null ? <span className={memTone}>{memPct.toFixed(1)}<span className="text-zinc-500">%</span></span> : null,
      chart: <Sparkline data={memPctHistory} min={0} max={100} color={glacier} height={32} strokeWidth={1.25} />
    },
    {
      key: 'dpc', icon: Activity, label: t('dashboard.dpcRate', 'DPCs por segundo'), onClick: () => onNavigate && onNavigate('monitor'),
      reading: dpcRate,
      value: dpcVal != null ? <span>{dpcVal}<span className="text-zinc-500"> /s</span></span> : null,
      chart: <Sparkline data={dpcHistory} min={0} max={Math.max(500, ...(dpcHistory || [500]))} color={glacier} height={32} strokeWidth={1.25} />
    }
  ];

  return (
    <div className="max-w-6xl mx-auto space-y-6">
      <PageHeader
        title={t('dashboard.title')}
        subtitle={t('dashboard.subtitle')}
        actions={
          <div role="status" className="flex items-center gap-2 h-8 px-3 rounded-md border border-zinc-800 bg-zinc-900/50 text-[12px] text-zinc-300 max-w-[360px]">
            <span className={`w-1.5 h-1.5 rounded-full shrink-0 ${statusDot}`} />
            <span className="truncate font-mono" title={statusLabel}>{statusLabel}</span>
          </div>
        }
      />

      {cleanFeedback && (
        <div role="status" className="animate-in rounded-lg border border-zinc-800 bg-zinc-900/60 px-3.5 py-2.5 text-[12.5px] text-zinc-300">
          {cleanFeedback}
        </div>
      )}

      {/* Metric strip: one instrument row, hairline dividers, label over mono value */}
      <section aria-label={t('dashboard.title')} className="grid grid-cols-2 md:grid-cols-3 xl:grid-cols-6 gap-px rounded-xl border border-zinc-800/80 bg-zinc-800/70 overflow-hidden">
        <MetricCell
          icon={Cpu}
          label={t('dashboard.cpu')}
          hint={t('dashboard.chart', 'Gráfico')}
          title={t('dashboard.cell.cpuTitle', 'Clique para abrir o Monitor de Sensores e Hardware')}
          onClick={() => onNavigate && onNavigate('monitor')}
          sub={cpuTopology?.logical_cores ? `${cpuTopology.logical_cores} threads` : null}
        >
          <Reading value={cpuLoad} unit="%" tone={cpuTone} />
        </MetricCell>

        <MetricCell
          icon={isOptimizingRam ? Loader2 : Layers}
          label={t('dashboard.ram')}
          hint={t('dashboard.free', 'Liberar')}
          title={t('dashboard.cell.ramTitle', 'Clique para otimizar a memória RAM e liberar WorkingSets')}
          onClick={handleOptimizeRam}
        >
          {isOptimizingRam
            ? <span className="text-[13px] text-zinc-400 font-sans">{t('dashboard.cleaning', 'Cleaning...')}</span>
            : <Reading value={memUsage} unit="%" tone={memTone} />}
        </MetricCell>

        <MetricCell
          icon={Trash2}
          label={t('dashboard.junk')}
          title={t('dashboard.cell.junkTitle', 'Clique para limpar arquivos temporários e cache')}
          onClick={handleCleanJunk}
          aside={
            <button
              type="button"
              onClick={() => { refreshJunk?.(true); }}
              disabled={junkLoading}
              title={t('dashboard.cell.junkRescan', 'Recalcular lixo e caches residuais')}
              aria-label={t('dashboard.cell.junkRescan', 'Recalcular lixo e caches residuais')}
              className="-my-1 -mr-1 p-1 rounded text-zinc-600 hover:text-blue-300 hover:bg-zinc-800 disabled:opacity-60"
            >
              <RefreshCw size={12} className={junkLoading ? 'animate-spin text-blue-300' : ''} />
            </button>
          }
          sub={<span className="text-blue-300 opacity-0 group-hover:opacity-100 transition-opacity font-sans">{t('dashboard.clean', 'Limpar')}</span>}
        >
          {isCleaningJunk
            ? <span className="text-[13px] text-zinc-400 font-sans">{t('dashboard.cleaning', 'Cleaning...')}</span>
            : (junkLoading && !junk) ? <Skel w="w-20" /> : <span className="text-zinc-50">{junkText}</span>}
        </MetricCell>

        <MetricCell
          icon={HardDrive}
          label={t('dashboard.diskActivity', 'Atividade de disco')}
          title={t('dashboard.cell.diskTitle', 'Clique para abrir as Otimizações de Disco e Sistema')}
          onClick={() => onNavigate && onNavigate('optimizer')}
          sub={diskReadBps != null && diskWriteBps != null
            ? <>R {(diskReadBps / 1024).toFixed(0)}<span className="text-zinc-600">K</span> · W {(diskWriteBps / 1024).toFixed(0)}<span className="text-zinc-600">K</span></>
            : diskActivity === 'pending' ? <span className="font-sans">{t('dashboard.checkingDrive', 'Checking C:')}</span> : null}
        >
          <Reading value={diskActivity} unit="%" tone={diskTone} />
        </MetricCell>

        <MetricCell
          icon={ArrowDownUp}
          label={t('dashboard.network')}
          title={t('dashboard.cell.netTitle', 'Clique para abrir Ferramentas e Diagnóstico de Rede')}
          onClick={() => onNavigate && onNavigate('networktools')}
          sub={txBps != null ? <>↑ {(txBps / 1024).toFixed(0)}<span className="text-zinc-600"> KB/s</span></> : null}
        >
          <Reading value={rxBps} scale={1 / 1024} digits={0} prefix="↓ " unit="KB/s" />
        </MetricCell>

        <MetricCell
          icon={Shield}
          label={t('dashboard.securityScore')}
          hint={t('dashboard.audit', 'Auditoria')}
          onClick={() => setSecurityOpen(true)}
        >
          {securityLoading && securityScore == null
            ? <Skel w="w-16" />
            : securityScore != null
              ? <span className={scoreTone}>{securityScore}<span className="text-[12px] text-zinc-500">/100</span></span>
              : <span className="text-[13px] text-zinc-500 font-sans">{t('dashboard.scoreOffline', 'Indisponível')}</span>}
        </MetricCell>
      </section>

      {/* Low-level telemetry */}
      <section className="dh-card overflow-hidden" aria-labelledby="dash-telemetry">
        <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-2 px-4 py-3 border-b border-zinc-800/80">
          <div className="flex items-baseline gap-2.5">
            <h2 id="dash-telemetry" className="dh-section-title">{t('dashboard.telemetryTitle', 'Telemetria de Baixo Nível & Kernel')}</h2>
            <span className="dh-tag">pdh · win32</span>
          </div>
          <dl className="flex items-center gap-4 text-[11.5px]">
            <div className="flex items-center gap-1.5">
              <dt className="flex items-center gap-1 text-zinc-500"><Clock size={13} /> Timer</dt>
              <dd className="font-mono text-zinc-100">
                {timerInfo?.current_ms != null && timerInfo.current_ms > 0
                  ? <>{timerInfo.current_ms.toFixed(4)}<span className="text-zinc-500"> ms</span></>
                  : <span className="text-zinc-600">--</span>}
              </dd>
            </div>
            {cpuTopology?.logical_cores ? (
              <div className="font-mono text-zinc-300">
                {cpuTopology.logical_cores}<span className="text-zinc-500"> threads</span>
                {cpuTopology.physical_cores ? <> · {cpuTopology.physical_cores}<span className="text-zinc-500"> cores</span></> : null}
              </div>
            ) : null}
          </dl>
        </div>

        <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-px bg-zinc-800/60">
          {telemetry.map(({ key, icon: Icon, label, onClick, reading, value, chart, title }: any) => (
            <div
              key={key}
              role="button"
              tabIndex={0}
              title={title}
              onClick={onClick}
              onKeyDown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); onClick?.(); } }}
              className="group bg-zinc-900 hover:bg-zinc-900/60 px-4 pt-3 pb-2.5 cursor-pointer outline-none focus-visible:bg-zinc-900/60 transition-colors min-w-0"
            >
              <div className="flex items-center justify-between gap-2">
                <span className="flex items-center gap-1.5 min-w-0 text-[11.5px] text-zinc-500" title={label}>
                  <Icon size={13} className="shrink-0 group-hover:text-blue-300 transition-colors" />
                  <span className="truncate">{label}</span>
                </span>
                <span className="font-mono text-[13px] text-zinc-50 tabular-nums whitespace-nowrap">{value ?? (reading === 'pending' ? <Skel w="w-10" h="h-3.5" /> : <Reading value={reading} />)}</span>
              </div>
              <div className="mt-2 h-8">{chart}</div>
            </div>
          ))}
        </div>
      </section>

      {/* Maintenance */}
      <section aria-labelledby="dash-maint" className="flex flex-col lg:flex-row lg:items-center justify-between gap-3">
        <h2 id="dash-maint" className="dh-section-title">{t('dashboard.quickMaintenance', 'Quick Maintenance Actions:').replace(/:\s*$/, '')}</h2>
        <div className="flex flex-wrap items-center gap-2">
          <button onClick={handleCleanJunk} disabled={isCleaningJunk} className="dh-btn dh-btn-primary dh-btn-sm">
            {isCleaningJunk ? <Loader2 size={13} className="animate-spin" /> : <Trash2 size={13} />}
            <span>{t('dashboard.cleanTempRecycle', 'Limpar arquivos temporários')}</span>
          </button>
          <button onClick={handleOptimizeRam} disabled={isOptimizingRam} className="dh-btn dh-btn-sm">
            {isOptimizingRam ? <Loader2 size={13} className="animate-spin" /> : <Layers size={13} />}
            <span>{t('dashboard.optimizeRam', 'Optimize RAM')}</span>
          </button>
          <button onClick={handleCreateRestorePoint} disabled={quickActionBusy === 'restore'} className="dh-btn dh-btn-sm">
            {quickActionBusy === 'restore' ? <Loader2 size={13} className="animate-spin" /> : <Shield size={13} />}
            <span>{t('dashboard.createRestorePoint', 'Restore Point')}</span>
          </button>
          <button onClick={handleRepairWindows} disabled={quickActionBusy === 'repair'} className="dh-btn dh-btn-sm">
            {quickActionBusy === 'repair' ? <Loader2 size={13} className="animate-spin" /> : <Wrench size={13} />}
            <span>{t('dashboard.repairWindows', 'Repair Windows (SFC)')}</span>
          </button>
          {onNavigate && (
            <button onClick={() => onNavigate('dlss5')} className="dh-btn dh-btn-ghost dh-btn-sm">
              <Sparkles size={13} />
              <span>DLSS 5 Manager</span>
            </button>
          )}
        </div>
      </section>

      {securityOpen && (
        <div className="fixed inset-0 z-50 bg-black/60 flex items-center justify-center p-4 animate-in" onClick={() => setSecurityOpen(false)}>
          <div
            ref={securityDialogRef}
            role="dialog"
            aria-modal="true"
            aria-labelledby="dash-sec-title"
            className="w-full max-w-2xl dh-card dh-raised bg-zinc-900 shadow-2xl"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="flex items-start justify-between gap-4 px-5 pt-4 pb-3.5 border-b border-zinc-800/80">
              <div>
                <h2 id="dash-sec-title" className="text-[15px] font-semibold tracking-[-0.002em] text-zinc-50">{t('dashboard.securityScoreTitle', 'System Security Score')}</h2>
                <p className="dh-help mt-0.5">{t('dashboard.securityScoreSubtitle', 'Native audit with 1-click issue resolution')}</p>
              </div>
              <button type="button" onClick={() => setSecurityOpen(false)} className="dh-btn dh-btn-sm">
                {t('common.close', 'Close')}
              </button>
            </div>

            <div className="px-5 py-4 space-y-4">
              <div className="flex items-baseline justify-between">
                <span className="text-[12px] text-zinc-500">{t('dashboard.consolidatedScore', 'Consolidated Score:').replace(/:\s*$/, '')}</span>
                <span className="font-mono text-[22px] leading-none tabular-nums">
                  {securityScore != null
                    ? <span className={securityScore >= 80 ? 'text-emerald-300' : scoreTone}>{securityScore}<span className="text-[13px] text-zinc-500">/100</span></span>
                    : securityLoading ? <Skel w="w-16" /> : <span className="text-zinc-600">--</span>}
                </span>
              </div>

              <div className="rounded-lg border border-zinc-800/80 divide-y divide-zinc-800/80 max-h-80 overflow-y-auto">
                {(securityChecks ?? []).length ? (
                  (securityChecks ?? []).map((c: any) => (
                    <div key={c.id} className="px-3.5 py-2.5 flex items-center justify-between gap-3 hover:bg-zinc-950/40 transition-colors">
                      <div className="min-w-0">
                        <div className="text-[12.5px] text-zinc-200 truncate">{t(`dashboard.sec.${c.id}`, c.title)}</div>
                        <div className="text-[11px] text-zinc-500 mt-0.5">{t('dashboard.sec.weight', 'Vale {n} pontos').replace('{n}', String(c.weight))}</div>
                      </div>
                      <div className="flex items-center gap-3 shrink-0">
                        <span className={`flex items-center gap-1.5 text-[11.5px] ${c.ok ? 'text-emerald-300' : 'text-amber-300'}`}>
                          <span className={`w-1.5 h-1.5 rounded-full ${c.ok ? 'bg-emerald-400' : 'bg-amber-400'}`} />
                          {c.ok ? t('dashboard.protected', 'Protected') : t('dashboard.riskDetected', 'Risk Detected')}
                        </span>
                        {!c.ok ? (
                          <button onClick={() => handleResolveSecurity(c.id)} className="dh-btn dh-btn-accent dh-btn-sm">
                            {t('common.resolve', 'Resolve')}
                          </button>
                        ) : (
                          <button onClick={() => handleResolveSecurity(c.id)} className="dh-btn dh-btn-ghost dh-btn-sm">
                            {t('common.adjust', 'Adjust')}
                          </button>
                        )}
                      </div>
                    </div>
                  ))
                ) : securityLoading ? (
                  <div className="p-3.5 space-y-3" aria-label={t('dashboard.sec.running', 'Executando a auditoria do sistema')}>
                    {[0, 1, 2, 3].map(i => (
                      <div key={i} className="flex items-center justify-between">
                        <Skel w="w-48" h="h-3" />
                        <Skel w="w-20" h="h-3" />
                      </div>
                    ))}
                  </div>
                ) : (
                  <p className="px-4 py-6 text-[12.5px] text-zinc-500 text-center">{t('dashboard.sec.none', 'Sem detalhes da auditoria.')}</p>
                )}
              </div>

              <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
                <span className="dh-help">{t('dashboard.checkGlobalWinSec', 'Check Windows Security Settings?')}</span>
                <button onClick={handleOpenWindowsSecurity} className="dh-btn dh-btn-sm">
                  <Shield size={13} />
                  <span>{t('dashboard.sec.open', 'Abrir a Segurança do Windows')}</span>
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {/* Recent activity */}
      <section className="dh-card p-4" aria-labelledby="dash-recent">
        <div className="flex items-center justify-between mb-2">
          <h2 id="dash-recent" className="dh-section-title">{t('dashboard.recent')}</h2>
          {activities.length > 0 ? <span className="dh-tag">{Math.min(6, activities.length)} / {activities.length}</span> : null}
        </div>

        {activities.length === 0 ? (
          <p className="py-5 text-[12.5px] text-zinc-500">{t('dashboard.noActivity', 'No activity recorded yet.')}</p>
        ) : (
          <ul className="divide-y divide-zinc-800/80">
            {activities.slice(0, 6).map((a: any) => {
              const text = activityText(a, t);
              return (
              <li key={a.id} className="flex items-center justify-between gap-4 py-2.5">
                <div className="flex items-center gap-3 min-w-0">
                  <span className="shrink-0">{(activityIcon as any)[a.type] ?? activityIcon.system}</span>
                  <div className="min-w-0">
                    <span className="block text-[12.5px] text-zinc-200 truncate">{text.label}</span>
                    {text.sublabel && <span className="block text-[11.5px] text-zinc-500 truncate">{text.sublabel}</span>}
                  </div>
                </div>
                <span className="shrink-0 text-[11px] text-zinc-500 font-mono whitespace-nowrap">{timeAgo(a.timestamp, t)}</span>
              </li>
              );
            })}
          </ul>
        )}
      </section>
      <ExtensionWidgets onNavigate={onNavigate} />
    </div>
  );
};

/** Cards contributed by installed extensions. */
function ExtensionWidgets({ onNavigate }: { onNavigate?: (page: string) => void }) {
  const { lang } = useI18n();
  const widgets = useExtensions().flatMap((e) => (e.extension?.widgets || []).map((w) => ({ ext: e, w })));
  if (!widgets.length) return null;
  return (
    <section className="grid gap-3 md:grid-cols-2">
      {widgets.map(({ ext, w }) => (
        <div key={`${ext.id}/${w.id}`} className="dh-card p-3">
          <p className="text-[12px] font-medium text-zinc-400 mb-2">{textIn(w.title, lang)} <span className="text-zinc-600">· {textIn(ext.name, lang)}</span></p>
          <ExtensionFrame extId={ext.id} contribution={w.id} kind="widgets" fixedHeight={undefined} onNavigate={onNavigate} />
        </div>
      ))}
    </section>
  );
}

export default Dashboard;
