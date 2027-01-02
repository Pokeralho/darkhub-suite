import React, { useCallback, useEffect, useRef, useState } from 'react';
import {
  AlertTriangle, Cpu, DownloadCloud, ExternalLink, Info, RefreshCw, ShieldCheck, XCircle
} from '../components/icons';
import PageHeader from '../components/ui/PageHeader';
import { useI18n } from '../i18n/I18nProvider';

type Adapter = NonNullable<Awaited<ReturnType<NonNullable<Window['darkhub']['driver']>['detect']>>['adapters']>[number];

const api = () => window.darkhub?.driver;

export default function DriverCenter() {
  const { t } = useI18n();
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [adapters, setAdapters] = useState<Adapter[]>([]);
  const [rebootPending, setRebootPending] = useState(false);
  const [notice, setNotice] = useState<{ ok: boolean; message: string } | null>(null);
  const mounted = useRef(true);
  const noticeTimer = useRef<number | null>(null);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      if (noticeTimer.current !== null) window.clearTimeout(noticeTimer.current);
    };
  }, []);

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const res = await api()?.detect();
      if (!mounted.current) return;
      if (!res?.ok) { setError(res?.error || t('driver.error', 'Failed to detect drivers.')); setAdapters([]); setRebootPending(false); return; }
      setAdapters(res.adapters ?? []);
      setRebootPending(Boolean(res.rebootPending));
    } catch (e: any) {
      if (mounted.current) setError(e?.message ?? String(e));
    } finally {
      if (mounted.current) setLoading(false);
    }
  }, [t]);

  useEffect(() => { load(); }, [load]);

  const openOfficial = async (vendor: string, kind: 'manual' | 'autoDetect' | 'app') => {
    setBusy(true);
    // A previous notice's timer must not clear this one early.
    if (noticeTimer.current !== null) { window.clearTimeout(noticeTimer.current); noticeTimer.current = null; }
    setNotice({ ok: true, message: t('driver.opening', 'Opening the official page...') });
    try {
      const r = await api()?.openOfficial({ vendor, kind });
      if (!mounted.current) return;
      if (!r?.ok) setNotice({ ok: false, message: r?.error || t('driver.openError', 'Could not open the official page.') });
      else setNotice({ ok: true, message: `${t('driver.opening', 'Opening the official page...')} ${r.url ?? ''}` });
    } catch (e: any) {
      if (mounted.current) setNotice({ ok: false, message: e?.message ?? String(e) });
    } finally {
      if (mounted.current) {
        setBusy(false);
        noticeTimer.current = window.setTimeout(() => { noticeTimer.current = null; setNotice(null); }, 4000);
      }
    }
  };

  const header = (
    <PageHeader
      title={t('driver.title', 'Driver Center')}
      subtitle={t('driver.subtitle', '')}
      actions={(
        <button onClick={load} disabled={loading || busy} className="dh-btn">
          <RefreshCw size={14} className={loading ? 'animate-spin' : ''} />
          {t('driver.refresh', 'Detect again')}
        </button>
      )}
    />
  );

  const field = (label: string, value: React.ReactNode) => (
    <div className="min-w-0">
      <dt className="text-[11.5px] text-zinc-500">{label}</dt>
      <dd className="mt-0.5 text-[12.5px] font-mono text-zinc-200 truncate">{value || '-'}</dd>
    </div>
  );

  // The one primary action of the view: the official download for the first adapter that has one.
  const primaryIndex = adapters.findIndex((a) => Boolean(a.officialSources));

  return (
    <div className="w-full max-w-5xl pb-16">
      {header}

      <div className="space-y-2 mb-5">
        <p className="flex items-start gap-2 text-[12.5px] text-zinc-400 max-w-[75ch]">
          <ShieldCheck size={14} className="shrink-0 mt-0.5 text-zinc-500" />
          <span>{t('driver.handoffNote', '')}</span>
        </p>

        {rebootPending ? (
          <div role="status" className="flex items-start gap-2 border-l-2 border-amber-300 pl-3 py-1 text-[12.5px] text-amber-200">
            <AlertTriangle size={14} className="shrink-0 mt-0.5" />
            <span>{t('driver.rebootPending', '')}</span>
          </div>
        ) : null}

        {notice ? (
          <div role="status" aria-live="polite" className={`flex items-start gap-2 border-l-2 pl-3 py-1 text-[12.5px] break-words ${notice.ok ? 'border-zinc-600 text-zinc-300' : 'border-red-400 text-red-300'}`}>
            {notice.ok ? <ExternalLink size={14} className="shrink-0 mt-0.5 text-zinc-500" /> : <XCircle size={14} className="shrink-0 mt-0.5" />}
            <span className="min-w-0 break-all">{notice.message}</span>
          </div>
        ) : null}

        {error ? (
          <div role="alert" className="flex items-start gap-2 border-l-2 border-red-400 pl-3 py-1 text-[12.5px] text-red-300 break-words">
            <XCircle size={14} className="shrink-0 mt-0.5" />
            <span className="min-w-0">{error}</span>
            <button onClick={load} disabled={loading} className="ml-1 underline underline-offset-2 text-red-200 hover:text-red-100 shrink-0">{t('driver.refresh', 'Detect again')}</button>
          </div>
        ) : null}
      </div>

      {error && !loading && adapters.length === 0 ? null : <h2 className="dh-section-title mb-2">
        {t('driver.adapters', 'Adaptadores de vídeo')}
        {!loading && adapters.length ? <span className="ml-1.5 font-mono text-[11.5px] font-normal text-zinc-500">{adapters.length}</span> : null}
      </h2>}

      {loading ? (
        <div role="status" aria-label={t('driver.detecting', 'Detecting...')} className="dh-card divide-y divide-zinc-800/80">
          {Array.from({ length: 2 }).map((_, i) => (
            <div key={i} className="p-4 space-y-4">
              <div className="h-4 w-64 max-w-full rounded bg-zinc-800/80 animate-pulse" />
              <div className="grid grid-cols-2 md:grid-cols-4 gap-4">
                {Array.from({ length: 4 }).map((__, j) => (
                  <div key={j} className="space-y-1.5">
                    <div className="h-3 w-16 rounded bg-zinc-800/80 animate-pulse" />
                    <div className="h-3.5 w-24 rounded bg-zinc-800/80 animate-pulse" />
                  </div>
                ))}
              </div>
            </div>
          ))}
        </div>
      ) : adapters.length === 0 && !error ? (
        <div className="dh-card px-4 py-6 flex items-center justify-between gap-3">
          <p className="text-[12.5px] text-zinc-500">{t('driver.none', 'No display adapter detected.')}</p>
          <button onClick={load} className="dh-btn dh-btn-sm"><RefreshCw size={14} />{t('driver.refresh', 'Detect again')}</button>
        </div>
      ) : adapters.length ? (
        <ul className="dh-card divide-y divide-zinc-800/80">
          {adapters.map((a, i) => {
            const src = a.officialSources;
            const warn = a.status && a.status.toLowerCase() !== 'ok' && a.status !== '0';
            return (
              <li key={`${a.pnpId || a.model}-${i}`} className="p-4">
                <div className="flex items-start justify-between gap-3 flex-wrap">
                  <div className="min-w-0 flex items-center gap-2.5 flex-wrap">
                    <Cpu size={16} className="text-zinc-500 shrink-0" />
                    <span className="text-[13.5px] font-semibold text-zinc-100 truncate">{a.model}</span>
                    <span className="dh-tag">{a.vendor}</span>
                    <span className="text-[11.5px] text-zinc-500">
                      {a.isDedicated ? t('driver.dedicated', 'Dedicated') : t('driver.integrated', 'Integrated')}
                    </span>
                    {warn ? (
                      <span className="text-[11.5px] inline-flex items-center gap-1 text-amber-300"><AlertTriangle size={12} />{a.status}</span>
                    ) : null}
                  </div>
                  {src ? (
                    <div className="flex flex-wrap gap-2">
                      <button disabled={busy} onClick={() => openOfficial(a.vendor, 'autoDetect')} className="dh-btn dh-btn-ghost dh-btn-sm">
                        {t('driver.official.autoDetect', 'Auto-detect')}<ExternalLink size={12} />
                      </button>
                      <button disabled={busy} onClick={() => openOfficial(a.vendor, 'app')} className="dh-btn dh-btn-ghost dh-btn-sm">
                        {t('driver.official.app', 'Vendor app')}<ExternalLink size={12} />
                      </button>
                      <button disabled={busy} onClick={() => openOfficial(a.vendor, 'manual')} className={`dh-btn dh-btn-sm ${i === primaryIndex ? 'dh-btn-primary' : ''}`}>
                        <DownloadCloud size={14} />{t('driver.official.manual', 'Official site')}
                      </button>
                    </div>
                  ) : null}
                </div>

                <dl className="mt-4 grid grid-cols-2 md:grid-cols-4 gap-4 pl-[26px]">
                  {field(t('driver.col.version', 'Driver version'), a.driverVersion || t('driver.unknownVersion', 'Unknown'))}
                  {field(t('driver.col.date', 'Driver date'), a.driverDate)}
                  {field(t('driver.col.provider', 'Provider'), a.driverProvider)}
                  {field(t('driver.col.vram', 'VRAM'), a.vramMb ? <>{a.vramMb}<span className="text-zinc-500"> MB</span></> : '-')}
                </dl>

                <div className="mt-3 pl-[26px] flex items-center gap-4 flex-wrap">
                  {!src ? (
                    <p className="dh-help flex items-center gap-1.5"><Info size={14} />{t('driver.official.none', '')}</p>
                  ) : null}
                  {a.pnpId ? <div className="text-[11px] font-mono text-zinc-600 truncate min-w-0">{a.pnpId}</div> : null}
                </div>
              </li>
            );
          })}
        </ul>
      ) : null}

      {adapters.length > 0 ? (
        <p className="mt-3 dh-help flex items-center gap-1.5"><Info size={14} className="shrink-0" />{t('driver.verifyHint', '')}</p>
      ) : null}
    </div>
  );
}
