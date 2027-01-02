import React, { useEffect, useRef, useState } from 'react';
import { AlertTriangle, RefreshCw } from 'lucide-react';
import { useI18n } from '../i18n/I18nProvider';

interface EmbeddedSitePageProps {
  title: string;
  subtitle: string;
  url: string;
  icon: React.ComponentType<{ size?: number; className?: string }>;
  /** Tailwind classes for the icon badge and spinner accent, e.g. 'bg-red-500/10 text-red-400'. */
  accent: string;
}

const USER_AGENT =
  'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36';

/** Shared shell for the DarkHub web services embedded through <webview> (LuluFlix, Juuzou). */
const EmbeddedSitePage: React.FC<EmbeddedSitePageProps> = ({ title, subtitle, url, icon: Icon, accent }) => {
  const { t } = useI18n();
  const [loading, setLoading] = useState(true);
  const [failed, setFailed] = useState<string | null>(null);
  const wvRef = useRef<HTMLElement>(null);

  useEffect(() => {
    const wv = wvRef.current as any;
    if (!wv) return;

    const onLoad = () => setLoading(false);
    const onFail = (e: any) => {
      // -3 (ERR_ABORTED) fires on in-page redirects/navigations; it is not a real failure.
      if (e?.errorCode === -3 || e?.isMainFrame === false) return;
      setLoading(false);
      setFailed(e?.errorDescription || String(e?.errorCode ?? ''));
    };

    wv.addEventListener('did-finish-load', onLoad);
    wv.addEventListener('did-fail-load', onFail);

    return () => {
      wv.removeEventListener('did-finish-load', onLoad);
      wv.removeEventListener('did-fail-load', onFail);
    };
  }, []);

  const reload = () => {
    setLoading(true);
    setFailed(null);
    const wv = wvRef.current as any;
    wv?.reload?.();
  };

  return (
    <div className="flex flex-col h-full min-h-[420px] gap-3 w-full animate-fadeIn">
      <div className="flex items-center justify-between gap-3 pb-3 border-b border-zinc-800/80 shrink-0">
        <div className="flex items-center gap-3 min-w-0">
          <div className={`p-2 rounded-lg ${accent}`}>
            <Icon size={18} />
          </div>
          <div className="min-w-0">
            <h1 className="text-lg font-bold text-zinc-100 tracking-tight truncate">{title}</h1>
            <p className="text-xs text-zinc-400 truncate">{subtitle}</p>
          </div>
        </div>
        <button
          onClick={reload}
          className="p-2 rounded-lg bg-zinc-800 hover:bg-zinc-700 text-zinc-400 hover:text-zinc-200 transition-colors shrink-0"
          title={t('common.reload', 'Recarregar')}
          aria-label={t('common.reload', 'Recarregar')}
        >
          <RefreshCw size={16} className={loading ? 'animate-spin motion-reduce:animate-none' : ''} />
        </button>
      </div>

      <div className="flex-1 bg-zinc-900 rounded-xl border border-zinc-800 overflow-hidden relative min-h-0">
        {loading && (
          <div className="absolute inset-0 flex items-center justify-center bg-zinc-900/80 z-10 pointer-events-none" role="status">
            <div className="flex flex-col items-center gap-3">
              <RefreshCw className={`animate-spin motion-reduce:animate-none ${accent.split(' ').find((c) => c.startsWith('text-')) ?? 'text-zinc-400'}`} size={28} />
              <p className="text-xs text-zinc-300">{t('embedded.connecting', 'Conectando a {name}...').replace('{name}', title)}</p>
            </div>
          </div>
        )}
        {failed && !loading && (
          <div className="absolute inset-0 flex items-center justify-center bg-zinc-900 z-10" role="alert">
            <div className="flex flex-col items-center gap-3 max-w-sm text-center px-4">
              <div className="p-3 bg-amber-500/10 text-amber-400 rounded-full"><AlertTriangle size={24} /></div>
              <p className="text-sm font-semibold text-zinc-100">{t('embedded.failedTitle', 'Não foi possível carregar a página')}</p>
              <p className="text-xs text-zinc-400">{t('embedded.failedBody', 'Verifique sua conexão com a internet e tente novamente.')}</p>
              {failed ? <p className="text-[11px] text-zinc-500 font-mono break-all">{failed}</p> : null}
              <button onClick={reload} className="px-4 py-2 bg-blue-600 hover:bg-blue-500 text-white text-xs font-semibold rounded-lg transition-colors flex items-center gap-2">
                <RefreshCw size={14} />
                <span>{t('common.retry', 'Tentar novamente')}</span>
              </button>
            </div>
          </div>
        )}
        <webview
          ref={wvRef}
          src={url}
          allowpopups={true}
          partition="persist:darkhub_media"
          useragent={USER_AGENT}
          style={{ display: 'flex', width: '100%', height: '100%' } as React.CSSProperties}
        />
      </div>
    </div>
  );
};

export default EmbeddedSitePage;
