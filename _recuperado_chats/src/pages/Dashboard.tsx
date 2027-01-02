# --- lines from 184 ---
  const { isHealthy, healthFactors } = useMemo(() => {
    const factors: string[] = [];
    let healthy = true;

    if (cpuVal != null && cpuVal >= 85) { healthy = false; factors.push(`CPU ${cpuVal.toFixed(0)}%`); }
    if (memPct != null && memPct >= 90) { healthy = false; factors.push(`RAM ${memPct.toFixed(0)}%`); }
    if (diskActivityVal != null && diskActivityVal >= 95) { healthy = false; factors.push(`Disco ${diskActivityVal.toFixed(0)}%`); }

    const dUseNum = parseFloat(diskUse);
    if (!isNaN(dUseNum) && dUseNum >= 90) { healthy = false; factors.push(`C: cheio ${dUseNum.toFixed(0)}%`); }

    const errorCount = [metrics?.cpu?.status, metrics?.ram?.status, metrics?.storage?.status, metrics?.network?.status]
      .filter(s => s === 'Error').length;
    if (errorCount >= 3) { factors.push('Sensores offline'); }

    return { isHealthy: healthy, healthFactors: factors };
  }, [cpuVal, memPct, diskActivityVal, diskUse, metrics]);

  const junkText = useMemo(() => {
    if (junkLoading && !junk) return 'Buscando...';
# --- lines from 350 ---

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