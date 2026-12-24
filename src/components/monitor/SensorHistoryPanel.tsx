import React, { useCallback, useEffect, useMemo, useState } from 'react';
import { AlertTriangle, FolderOpen, Square, Save } from '../icons';
import { useI18n } from '../../i18n/I18nProvider';
import { visibleInterval } from '../../utils/visibleInterval';
import type { SensorAlerts, SensorHistoryData, SensorMetricId, SensorRecorderStatus, SensorSeries } from '../../global';

const api = () => window.darkhub?.sensors;

const LABELS: Record<SensorMetricId, string> = {
  cpuTemp: 'Temperatura da CPU', gpuTemp: 'Temperatura da GPU', gpuHotspot: 'Ponto mais quente da GPU', diskTemp: 'Disco mais quente',
  cpuLoad: 'Uso da CPU', gpuLoad: 'Uso da GPU', ramUsed: 'Uso de RAM', diskActivity: 'Atividade do disco',
  cpuClock: 'Clock da CPU', gpuClock: 'Clock da GPU', cpuPower: 'Potência da CPU', gpuPower: 'Potência da GPU',
  netDown: 'Download', netUp: 'Upload'
};
const ORDER = Object.keys(LABELS) as SensorMetricId[];
const RANGES = [5, 15, 60] as const;

export function formatReading(v: number | null | undefined, unit: string, lang: string) {
  if (v == null || !Number.isFinite(v)) return '--';
  if (unit === 'B/s') {
    const u = ['B/s', 'KB/s', 'MB/s', 'GB/s'];
    let i = 0; let x = v;
    while (x >= 1024 && i < u.length - 1) { x /= 1024; i++; }
    return `${x.toLocaleString(lang, { maximumFractionDigits: i > 1 ? 1 : 0 })} ${u[i]}`;
  }
  const n = v.toLocaleString(lang, { maximumFractionDigits: unit === 'MHz' ? 0 : 1 });
  return unit === '%' ? `${n}%` : `${n} ${unit}`;
}

/** Top of the scale: percentages always 0-100 and temperatures at least 0-100, so two charts can be compared by eye. */
function scaleMax(s: SensorSeries, limit: number | null) {
  if (s.unit === '%') return 100;
  const top = Math.max(s.stats?.max ?? 0, limit ?? 0);
  if (s.unit === '°C') return Math.max(100, top);
  if (!top) return 1;
  const mag = 10 ** Math.floor(Math.log10(top));
  return Math.ceil((top * 1.05) / (mag / 2)) * (mag / 2);
}

const W = 600;
const H = 100;

/** One reading over time: average line, min-max band per bucket, gaps where nothing was read, optional limit. */
function SensorChart({ label, series, limit, hover, onHover, timeAt }: {
  label: string; series: SensorSeries; limit: number | null; hover: number | null; onHover: (i: number | null) => void; timeAt: (i: number) => string;
}) {
  const { t, lang } = useI18n();
  const max = scaleMax(series, limit);
  const n = series.data.length;
  const paths = useMemo(() => {
    const x = (i: number) => (n > 1 ? (i / (n - 1)) * W : 0);
    const y = (v: number) => H - Math.min(1, Math.max(0, v / max)) * H;
    // up to two empty buckets are sampling jitter, not a gap
    const runs: number[][] = [];
    series.data.forEach((d, i) => {
      if (!d) return;
      const run = runs[runs.length - 1];
      if (run && i - run[run.length - 1] <= 3) run.push(i); else runs.push([i]);
    });
    const line = runs.map((r) => r.map((i, k) => `${k ? 'L' : 'M'}${x(i).toFixed(1)} ${y(series.data[i]!.avg).toFixed(1)}`).join('') + (r.length === 1 ? 'h1' : '')).join('');
    const band = runs.filter((r) => r.length > 1).map((r) => `M${r.map((i) => `${x(i).toFixed(1)} ${y(series.data[i]!.max).toFixed(1)}`).join('L')}L${[...r].reverse().map((i) => `${x(i).toFixed(1)} ${y(series.data[i]!.min).toFixed(1)}`).join('L')}Z`).join('');
    return { line, band };
  }, [series, max, n]);

  const at = hover != null ? series.data[hover] : null;
  const over = limit != null && series.last != null && series.last >= limit;

  return (
    <figure className="bg-zinc-950 px-4 pt-3.5 pb-3 min-w-0">
      <figcaption className="flex justify-between items-baseline gap-3">
        <span className="text-[12px] text-zinc-400 truncate">{label}</span>
        <span className={`flex items-center gap-1.5 font-mono text-[17px] leading-none tabular-nums whitespace-nowrap ${over ? 'text-red-300' : 'text-zinc-50'}`}>
          {over ? <AlertTriangle size={13} /> : null}
          {hover != null ? (at ? formatReading(at.avg, series.unit, lang) : '--') : formatReading(series.last, series.unit, lang)}
        </span>
      </figcaption>
      <div
        className="relative h-20 mt-2.5 cursor-crosshair"
        onPointerMove={(e) => { const r = e.currentTarget.getBoundingClientRect(); onHover(Math.max(0, Math.min(n - 1, Math.round(((e.clientX - r.left) / r.width) * (n - 1))))); }}
        onPointerLeave={() => onHover(null)}
      >
        <svg viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" className="absolute inset-0 w-full h-full overflow-visible" aria-hidden="true">
          <line x1="0" x2={W} y1={H} y2={H} className="stroke-zinc-800" vectorEffect="non-scaling-stroke" />
          <line x1="0" x2={W} y1={H / 2} y2={H / 2} className="stroke-zinc-800/60" vectorEffect="non-scaling-stroke" />
          {limit != null ? <line x1="0" x2={W} y1={H - (limit / max) * H} y2={H - (limit / max) * H} className="stroke-red-400/70" strokeDasharray="4 4" vectorEffect="non-scaling-stroke" /> : null}
          <path d={paths.band} className="fill-blue-400/20" />
          <path d={paths.line} fill="none" className="stroke-blue-400" strokeWidth={1.75} strokeLinejoin="round" strokeLinecap="round" vectorEffect="non-scaling-stroke" />
          {hover != null && n > 1 ? <line x1={(hover / (n - 1)) * W} x2={(hover / (n - 1)) * W} y1="0" y2={H} className="stroke-zinc-500" vectorEffect="non-scaling-stroke" /> : null}
        </svg>
        <span className="absolute left-0 -top-1.5 text-[10px] font-mono text-zinc-500 pointer-events-none">{formatReading(max, series.unit, lang)}</span>
      </div>
      <dl className="mt-2 flex justify-between gap-3 text-[11px] text-zinc-500">
        {hover != null ? (
          <div className="flex gap-3"><dt className="font-mono text-zinc-400">{timeAt(hover)}</dt><dd>{at ? `${formatReading(at.min, series.unit, lang)} - ${formatReading(at.max, series.unit, lang)}` : t('monitor.hist.noData', 'sem leitura')}</dd></div>
        ) : ([['min', t('monitor.stats.min', 'Mín')], ['avg', t('monitor.stats.avg', 'Média')], ['max', t('monitor.stats.max', 'Máx')]] as const).map(([k, name]) => (
          <div key={k} className="flex gap-1.5"><dt>{name}</dt><dd className="font-mono text-zinc-300">{formatReading(series.stats?.[k], series.unit, lang)}</dd></div>
        ))}
      </dl>
    </figure>
  );
}

const ALERT_FIELDS: { id: keyof SensorAlerts['limits']; min: number; max: number; fallback: number }[] = [
  { id: 'cpuTemp', min: 50, max: 110, fallback: 90 },
  { id: 'gpuTemp', min: 50, max: 110, fallback: 85 },
  { id: 'diskTemp', min: 35, max: 90, fallback: 65 }
];

function LimitField({ label, value, min, max, fallback, disabled, onChange }: { label: string; value: number | null; min: number; max: number; fallback: number; disabled: boolean; onChange: (v: number | null) => void }) {
  const [draft, setDraft] = useState(String(value ?? fallback));
  useEffect(() => { if (value != null) setDraft(String(value)); }, [value]);
  const commit = () => {
    const n = Math.round(Number(draft));
    const v = Number.isFinite(n) && draft.trim() ? Math.min(max, Math.max(min, n)) : value ?? fallback;
    setDraft(String(v));
    if (v !== value) onChange(v);
  };
  return (
    <div className="flex items-center gap-2">
      <label className="flex items-center gap-2 cursor-pointer select-none text-[12.5px] text-zinc-300">
        <input type="checkbox" checked={value != null} disabled={disabled} onChange={(e) => onChange(e.target.checked ? Number(draft) || fallback : null)} />
        {label}
      </label>
      <input type="number" min={min} max={max} value={draft} disabled={disabled || value == null} aria-label={`${label} (°C)`} onChange={(e) => setDraft(e.target.value)} onBlur={commit}
        onKeyDown={(e) => { if (e.key === 'Enter') commit(); }} className="dh-input w-16 text-center font-mono" />
      <span className="text-[12px] text-zinc-500">°C</span>
    </div>
  );
}

/** Last hour of the main readings, temperature alerts and recording to CSV. */
export default function SensorHistoryPanel() {
  const { t, lang } = useI18n();
  const [minutes, setMinutes] = useState<(typeof RANGES)[number]>(5);
  const [data, setData] = useState<SensorHistoryData | null>(null);
  const [st, setSt] = useState<SensorRecorderStatus | null>(null);
  const [hover, setHover] = useState<number | null>(null);
  const [histError, setHistError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let on = true;
    const tick = () => {
      api()?.history({ minutes }).then((r) => { if (!on) return; if (r.ok) { setData(r); setHistError(null); } else setHistError(r.error || '?'); }).catch((e) => { if (on) setHistError(String(e?.message ?? e)); });
      api()?.status().then((r) => { if (on && r.ok) setSt(r); }).catch(() => {});
    };
    tick();
    const stop = visibleInterval(tick, minutes === 5 ? 1500 : 4000);
    return () => { on = false; stop(); };
  }, [minutes]);

  const apply = useCallback(async (p: Promise<SensorRecorderStatus> | undefined) => {
    setError(null);
    try {
      const r = await p;
      if (!r) return;
      if (r.ok) setSt(r); else setError(r.error || t('monitor.hw.error', 'Erro'));
    } catch (e: any) { setError(String(e?.message ?? e)); }
  }, [t]);

  const alerts = st?.alerts;
  const saveAlerts = (next: SensorAlerts) => { void apply(api()?.setAlerts({ alerts: next, lang: lang === 'pt-BR' ? 'pt-BR' : 'en-US' })); };
  const shown = data ? ORDER.filter((id) => data.metrics[id]?.stats) : [];
  const missing = data ? ORDER.filter((id) => !data.metrics[id]?.stats) : [];
  const label = (id: SensorMetricId) => t(`monitor.hist.m.${id}`, LABELS[id]);
  const timeAt = (i: number) => new Date((data?.from ?? 0) + i * (data?.step ?? 0)).toLocaleTimeString(lang);
  const rec = st?.recording;

  return (
    <div className="space-y-6 animate-in">
      <section className="space-y-3" aria-labelledby="mon-hist">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 id="mon-hist" className="dh-section-title">{t('monitor.hist.title', 'Histórico')}</h2>
            <p className="dh-help">{t('monitor.hist.help', 'Guarda a última hora enquanto o DarkHub lê os sensores. A faixa clara mostra o mínimo e o máximo de cada ponto.')}</p>
          </div>
          <div className="flex items-center gap-1 p-0.5 rounded-lg border border-zinc-800" role="group" aria-label={t('monitor.hist.range', 'Período')}>
            {RANGES.map((m) => (
              <button key={m} aria-pressed={minutes === m} onClick={() => { setHover(null); setMinutes(m); }}
                className={`h-7 px-2.5 rounded-md text-xs font-medium transition-colors ${minutes === m ? 'bg-zinc-800 text-zinc-50' : 'text-zinc-400 hover:text-zinc-200'}`}>{m} min</button>
            ))}
          </div>
        </div>
        {shown.length ? (
          <div className="grid grid-cols-1 xl:grid-cols-2 gap-px rounded-xl border border-zinc-800/80 bg-zinc-800/70 overflow-hidden">
            {shown.map((id) => (
              <SensorChart key={id} label={label(id)} series={data!.metrics[id]} hover={hover} onHover={setHover} timeAt={timeAt}
                limit={alerts?.enabled && id in alerts.limits ? alerts.limits[id as keyof SensorAlerts['limits']] : null} />
            ))}
            {shown.length % 2 ? <div className="hidden xl:block bg-zinc-950" aria-hidden="true" /> : null}
          </div>
        ) : histError ? <p role="alert" className="text-[12.5px] text-red-300">{t('monitor.hist.failed', 'Não foi possível ler o histórico:')} {histError}</p> : <p className="text-[12.5px] text-zinc-500">{t('monitor.hist.empty', 'Coletando as primeiras leituras...')}</p>}
        {shown.length && missing.length ? (
          <p className="dh-help">{t('monitor.hist.missing', 'Sem leitura neste PC agora:')} {missing.map(label).join(', ')}. {t('monitor.hist.missingHow', 'As leituras da CPU precisam dos sensores avançados e do DarkHub como administrador.')}</p>
        ) : null}
      </section>

      <section className="dh-card p-4 space-y-3" aria-labelledby="mon-alerts">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="max-w-[75ch]">
            <h2 id="mon-alerts" className="dh-section-title">{t('monitor.alerts.title', 'Alertas de temperatura')}</h2>
            <p className="dh-help">{t('monitor.alerts.help', 'Avisa pelo Windows quando a temperatura fica 10 segundos acima do limite, mesmo com o DarkHub minimizado. Os sensores continuam ligados enquanto os alertas estiverem ativos.')}</p>
          </div>
          <button className={`dh-btn dh-btn-sm ${alerts?.enabled ? '' : 'dh-btn-accent'}`} disabled={!alerts} aria-pressed={alerts?.enabled ?? false} onClick={() => alerts && saveAlerts({ ...alerts, enabled: !alerts.enabled })}>
            {alerts?.enabled ? t('monitor.alerts.off', 'Desligar alertas') : t('monitor.alerts.on', 'Ligar alertas')}
          </button>
        </div>
        {alerts ? (
          <div className="flex flex-wrap gap-x-8 gap-y-2">
            {ALERT_FIELDS.map((f) => (
              <LimitField key={f.id} label={{ cpuTemp: 'CPU', gpuTemp: 'GPU', diskTemp: t('monitor.alerts.disk', 'Disco') }[f.id]} value={alerts.limits[f.id]} min={f.min} max={f.max} fallback={f.fallback}
                disabled={!alerts.enabled} onChange={(v) => saveAlerts({ ...alerts, limits: { ...alerts.limits, [f.id]: v } })} />
            ))}
          </div>
        ) : null}
      </section>

      <section className="dh-card p-4 flex flex-wrap items-start justify-between gap-3" aria-labelledby="mon-rec">
        <div className="min-w-0 max-w-[75ch]">
          <h2 id="mon-rec" className="dh-section-title">{t('monitor.rec.title', 'Gravar em planilha')}</h2>
          <p className="dh-help">{t('monitor.rec.help', 'Uma linha por segundo com todas as leituras, inclusive a lista completa dos sensores avançados. Continua com o DarkHub minimizado.')}</p>
          {rec ? <p role="status" className="mt-2 text-[12.5px] text-zinc-300 break-all"><span className="font-mono text-zinc-50">{rec.rows.toLocaleString(lang)}</span> {t('monitor.rec.rows', 'linhas gravadas em')} <span className="font-mono text-zinc-400">{rec.file}</span></p>
            : st?.lastFile ? <p role="status" className="mt-2 text-[12.5px] text-zinc-300 break-all">{t('monitor.rec.saved', 'Gravação salva em')} <span className="font-mono text-zinc-400">{st.lastFile}</span></p> : null}
          {error || st?.error ? <p role="alert" className="mt-2 text-[12.5px] text-red-300">{error || `${t('monitor.rec.failed', 'A gravação parou:')} ${st?.error}`}</p> : null}
        </div>
        <div className="flex gap-2 shrink-0">
          {!rec && st?.lastFile ? <button className="dh-btn dh-btn-sm dh-btn-ghost" onClick={() => void api()?.showRecording()}><FolderOpen size={14} />{t('monitor.rec.show', 'Mostrar na pasta')}</button> : null}
          <button className="dh-btn dh-btn-sm" disabled={!st} onClick={() => void apply(api()?.record({ on: !rec, lang: lang === 'pt-BR' ? 'pt-BR' : 'en-US' }))}>
            {rec ? <Square size={14} /> : <Save size={14} />}{rec ? t('monitor.rec.stop', 'Parar gravação') : t('monitor.rec.start', 'Gravar')}
          </button>
        </div>
      </section>
    </div>
  );
}
