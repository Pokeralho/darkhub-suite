import React, { useEffect, useState, useRef } from 'react';
import {
  Download,
  Search,
  CheckCircle,
  AlertCircle,
  Loader2,
  Cookie,
  FolderOpen,
  RefreshCw,
  Music,
  Video,
  Sliders,
  Clock,
  Eye,
  ListMusic,
  Image as ImageIcon,
  Tag
} from '../components/icons';
import { useI18n } from '../i18n/I18nProvider';
import { HelpTip } from '../components/HelpTip';
import PageHeader from '../components/ui/PageHeader';
import type { YoutubeInfo, YoutubeProgress } from '../global';

type DownloadPreset =
  | 'video-1080p'
  | 'video-4k'
  | 'video-1440p'
  | 'video-720p'
  | 'video-480p'
  | 'audio-mp3'
  | 'audio-m4a'
  | 'audio-wav'
  | 'audio-flac'
  | 'audio-opus'
  | 'custom';

type DownloadProgressState = Partial<Omit<YoutubeProgress, 'stage'>> & { stage: YoutubeProgress['stage'] | 'preparing'; percent: number };

interface VideoExtraOptions {
  container: 'mp4' | 'mkv' | 'webm';
  codec: 'best' | 'h264' | 'av1';
  subtitles: boolean;
  autoSubs: boolean;
  subLangs: string;
  chapters: '' | 'embed' | 'split';
  sponsorBlock: string[];
  sponsorMode: 'remove' | 'mark';
  trimStart: string;
  trimEnd: string;
  playlistItems: string;
  rateLimit: string;
  skipDownloaded: boolean;
  writeDescription: boolean;
  writeThumbnail: boolean;
}

const DEFAULT_EXTRA: VideoExtraOptions = {
  container: 'mp4', codec: 'best', subtitles: false, autoSubs: false, subLangs: 'pt.*,en.*', chapters: 'embed',
  sponsorBlock: [], sponsorMode: 'remove', trimStart: '', trimEnd: '', playlistItems: '', rateLimit: '',
  skipDownloaded: false, writeDescription: false, writeThumbnail: false
};

// player_client ids the engine accepts; '' lets yt-dlp choose, which is what works when YouTube changes something
const CLIENTS = ['', 'tv', 'mweb', 'web_safari', 'web_embedded'];
const VIDEO_PRESETS: { id: DownloadPreset; height: number; label: string }[] = [
  { id: 'video-4k', height: 2160, label: '2160p (4K)' },
  { id: 'video-1440p', height: 1440, label: '1440p (2K)' },
  { id: 'video-1080p', height: 1080, label: '1080p' },
  { id: 'video-720p', height: 720, label: '720p' },
  { id: 'video-480p', height: 480, label: '480p' }
];
const AUDIO_PRESETS: { id: DownloadPreset; label: string }[] = [
  { id: 'audio-mp3', label: 'MP3 320 kbps' },
  { id: 'audio-m4a', label: 'M4A' },
  { id: 'audio-opus', label: 'Opus' },
  { id: 'audio-flac', label: 'FLAC' },
  { id: 'audio-wav', label: 'WAV' }
];
const COVER_FORMATS = ['audio-mp3', 'audio-m4a', 'audio-opus', 'audio-flac'];

const SPONSOR_CATEGORIES = ['sponsor', 'selfpromo', 'interaction', 'intro', 'outro', 'preview', 'music_offtopic', 'filler'];

type DownloadResult = Awaited<ReturnType<NonNullable<typeof window.darkhub>['youtube']['download']>>;
// The download outlives the screen: leaving and coming back finds it still running, or its result.
let running: Promise<DownloadResult> | null = null;
let unseen: DownloadResult | null = null;

const YoutubeDownloader = () => {
  const { t, lang: language } = useI18n();
  const [url, setUrl] = useState('');
  const [info, setInfo] = useState<YoutubeInfo | null>(null);
  const [isSearching, setIsSearching] = useState(false);
  const [isDownloading, setIsDownloading] = useState(false);
  const [downloadStatus, setDownloadStatus] = useState<{ ok: boolean; msg: string; hint?: string; detail?: string; canShow?: boolean } | null>(null);
  const [engine, setEngine] = useState<{ version: string | null; busy: boolean } | null>(null);
  const [preset, setPreset] = useState<DownloadPreset>('video-1080p');
  const [customFormatId, setCustomFormatId] = useState<string>('');
  const [progress, setProgress] = useState<DownloadProgressState | null>(null);

  const [downloadEntirePlaylist, setDownloadEntirePlaylist] = useState<boolean>(true);
  const [embedThumbnail, setEmbedThumbnail] = useState<boolean>(true);
  // extra yt-dlp options (see electron/services/ytdlpOptions.js), remembered between sessions
  const [extra, setExtra] = useState<VideoExtraOptions>(() => {
    try { return { ...DEFAULT_EXTRA, ...JSON.parse(localStorage.getItem('dh.video.extra') || '{}') }; } catch { return DEFAULT_EXTRA; }
  });
  const patchExtra = (p: Partial<VideoExtraOptions>) => setExtra((prev) => {
    const next = { ...prev, ...p };
    try { localStorage.setItem('dh.video.extra', JSON.stringify({ ...next, trimStart: '', trimEnd: '', playlistItems: '' })); } catch { /* storage off */ }
    return next;
  });
  const toggleSponsor = (c: string) => patchExtra({ sponsorBlock: extra.sponsorBlock.includes(c) ? extra.sponsorBlock.filter((x) => x !== c) : [...extra.sponsorBlock, c] });
  const [embedMetadata, setEmbedMetadata] = useState<boolean>(true);

  // the link the card on screen came from: the box may hold another one by the time Download is clicked
  const [infoUrl, setInfoUrl] = useState('');
  const mounted = useRef(true);

  const [showAdvanced, setShowAdvanced] = useState(false);
  const [cookiesPath, setCookiesPath] = useState<string | null>(null);
  const [cookiesFromBrowser, setCookiesFromBrowser] = useState<string>('');
  const [client, setClient] = useState<string>('');
  const [sleepIntervalSec, setSleepIntervalSec] = useState<number>(0);

  useEffect(() => {
    const saved = localStorage.getItem('darkhub.youtube.cookiesPath');
    if (saved) setCookiesPath(saved);
    const savedBrowser = localStorage.getItem('darkhub.youtube.cookiesFromBrowser');
    if (savedBrowser) setCookiesFromBrowser(savedBrowser);
    const savedClient = localStorage.getItem('darkhub.youtube.client');
    // 'android,web' and the other clients YouTube no longer serves fall back to automatic
    if (savedClient && CLIENTS.includes(savedClient)) setClient(savedClient);
    else localStorage.removeItem('darkhub.youtube.client');
    const savedSleep = localStorage.getItem('darkhub.youtube.sleepIntervalSec');
    if (savedSleep) setSleepIntervalSec(Number(savedSleep) || 0);

    if (window.darkhub?.youtube?.onProgress) {
      const unsubscribe = window.darkhub.youtube.onProgress((data) => {
        setProgress(data);
      });
      return () => unsubscribe();
    }
  }, []);

  const fail = (res: { code?: string; detail?: string; canceled?: boolean }) => {
    const code = res?.code || 'unknown';
    const known = t(`youtube.err.${code}`, '');
    const hint = t(`youtube.errHint.${code}`, '');
    setDownloadStatus({ ok: false, msg: known || t('youtube.err.unknown', 'O download não funcionou.'), hint: hint || undefined, detail: res?.detail });
    if (['bot', 'age', 'private', 'cookies-browser', 'cookies-missing'].includes(code)) setShowAdvanced(true);
  };

  const checkEngine = async (update: boolean) => {
    if (!window.darkhub?.youtube?.engine) return;
    setEngine((e) => ({ version: e?.version ?? null, busy: true }));
    const res = await window.darkhub.youtube.engine({ update }).catch((e: any) => ({ ok: false as const, code: 'network', detail: String(e?.message ?? e) }));
    setEngine((e) => ({ version: res.ok ? res.version : e?.version ?? null, busy: false }));
    if (!update) return;
    if (res.ok) setDownloadStatus({ ok: true, msg: t('youtube.engineOk', 'Motor de download na versão mais recente.') });
    else setDownloadStatus({ ok: false, msg: t('youtube.engineFail', 'Não foi possível atualizar o motor de download.'), detail: res.detail });
  };

  useEffect(() => { void checkEngine(false); }, []); // eslint-disable-line react-hooks/exhaustive-deps

  const handlePickCookies = async () => {
    if (!window.darkhub) return;
    const res = await window.darkhub.dialog.selectFiles({
      title: t('youtube.cookieFileTitle', 'Selecionar arquivo de cookies (cookies.txt)'),
      filters: [{ name: 'Cookies (*.txt)', extensions: ['txt'] }]
    });
    const p = res?.filePaths?.[0];
    if (!res?.canceled && p) {
      setCookiesPath(p);
      localStorage.setItem('darkhub.youtube.cookiesPath', p);
      setDownloadStatus({
        ok: true,
        msg: t('youtube.cookiesSuccess', 'Cookies importados com sucesso! Agora você pode buscar qualquer vídeo restrito.')
      });
    }
  };

  const handleClearCookies = () => {
    setCookiesPath(null);
    localStorage.removeItem('darkhub.youtube.cookiesPath');
    setDownloadStatus({
      ok: true,
      msg: t('youtube.cookiesRemoved', 'Cookies removidos.')
    });
  };

  const handleChangeBrowserCookies = (value: string) => {
    setCookiesFromBrowser(value);
    if (value) localStorage.setItem('darkhub.youtube.cookiesFromBrowser', value);
    else localStorage.removeItem('darkhub.youtube.cookiesFromBrowser');
  };

  const handleChangeClient = (value: string) => {
    setClient(value);
    if (value) localStorage.setItem('darkhub.youtube.client', value);
    else localStorage.removeItem('darkhub.youtube.client');
  };

  const handleChangeSleep = (value: number) => {
    const v = Number.isFinite(value) ? value : 0;
    setSleepIntervalSec(v);
    localStorage.setItem('darkhub.youtube.sleepIntervalSec', String(v));
  };

  const handleSearch = async () => {
    if (!url.trim() || isDownloading || isSearching) return;
    const link = url.trim();
    setIsSearching(true);
    setInfo(null);
    setDownloadStatus(null);
    setProgress(null);

    if (window.darkhub) {
      try {
        const res = await window.darkhub.youtube.getVideoInfo({ url: link, cookiesPath, cookiesFromBrowser, client });
        if (res.ok) {
          setInfo(res.info);
          setInfoUrl(link);
          // a cut or an item list belongs to the video it was typed for
          patchExtra({ trimStart: '', trimEnd: '', playlistItems: '' });
          setCustomFormatId('');
          setPreset((prev) => (prev === 'custom' ? 'video-1080p' : prev));
        } else fail(res);
      } catch (err: any) {
        fail({ detail: err?.message ?? String(err) });
      }
    }
    setIsSearching(false);
  };

  // the pending download call itself resolves with { canceled: true } and updates the screen
  const handleCancelDownload = () => { void window.darkhub?.youtube?.cancel?.(); };

  const showResult = (res: DownloadResult) => {
    if (res.ok && res.failed > 0) {
      setDownloadStatus({
        ok: true, canShow: true, detail: res.detail,
        msg: t('youtube.partial', '{count} arquivo(s) salvo(s), {failed} com falha.').replace('{count}', String(res.count)).replace('{failed}', String(res.failed))
      });
    } else if (res.ok && res.count === 0) {
      setDownloadStatus({ ok: true, msg: t('youtube.nothingNew', 'Nada novo para baixar: tudo aqui já tinha sido baixado.') });
    } else if (res.ok && res.existing && res.existing === res.count) {
      setDownloadStatus({ ok: true, canShow: true, msg: t('youtube.alreadyThere', 'Este arquivo já estava na pasta.') });
    } else if (res.ok) {
      setDownloadStatus({
        ok: true, canShow: true,
        msg: res.count > 1 ? t('youtube.savedMany', '{count} arquivos salvos.').replace('{count}', String(res.count)) : t('youtube.savedOne', 'Arquivo salvo.')
      });
    } else if ('canceled' in res && res.canceled) {
      setDownloadStatus({ ok: true, msg: t('youtube.cancelled', 'Download cancelado.'), canShow: res.count > 0 });
    } else fail(res);
  };

  /** Follows a download started here or before the screen was left. */
  const follow = async (call: Promise<DownloadResult>) => {
    setIsDownloading(true);
    try {
      const res = await call;
      if (!mounted.current) return;
      unseen = null;
      showResult(res);
    } catch (err: any) {
      if (mounted.current) fail({ detail: err?.message ?? String(err) });
    } finally {
      if (mounted.current) { setIsDownloading(false); setProgress(null); }
    }
  };

  useEffect(() => {
    mounted.current = true;
    if (running) { setProgress({ stage: 'preparing', percent: 0 }); void follow(running); } else if (unseen) { showResult(unseen); unseen = null; }
    return () => { mounted.current = false; };
  }, []); // eslint-disable-line react-hooks/exhaustive-deps

  const handleDownload = async () => {
    if (!infoUrl || !info || !window.darkhub) return;
    setDownloadStatus(null);
    try {
      const folder = await window.darkhub.dialog.selectFolder({ title: t('youtube.selectFolder', 'Selecionar pasta de destino') });
      if (folder.canceled || !folder.folderPath) return;
      setIsDownloading(true);
      setProgress({ stage: 'preparing', percent: 0 });
      const call = window.darkhub.youtube.download({
        url: infoUrl,
        outputDir: folder.folderPath,
        formatId: preset === 'custom' ? customFormatId : '',
        mode: preset === 'custom' ? 'video' : preset,
        cookiesPath,
        cookiesFromBrowser,
        client,
        sleepIntervalSec,
        downloadEntirePlaylist: info.isPlaylist ? downloadEntirePlaylist : undefined,
        embedThumbnail,
        embedMetadata,
        extra: info.isPlaylist && downloadEntirePlaylist ? extra : { ...extra, playlistItems: '' }
      });
      unseen = null;
      running = call;
      call.then((x) => { unseen = x; }, () => {}).finally(() => { if (running === call) running = null; });
      await follow(call);
    } catch (err: any) {
      fail({ detail: err?.message ?? String(err) });
    }
  };

  const showLast = async () => {
    const res = await window.darkhub?.youtube?.showLast?.();
    if (res && !res.ok) setDownloadStatus({ ok: false, msg: t('youtube.err.file-missing', 'O arquivo não está mais na pasta.') });
  };

  const formatBytes = (n?: number | null) => {
    if (!n) return '';
    const units = ['B', 'KB', 'MB', 'GB'];
    const i = Math.min(units.length - 1, Math.floor(Math.log(n) / Math.log(1024)));
    return `${(n / 1024 ** i).toLocaleString(language, { maximumFractionDigits: i > 1 ? 1 : 0 })} ${units[i]}`;
  };

  const stageLabel = (p: DownloadProgressState) => {
    const label = {
      preparing: t('youtube.stage.preparing', 'Preparando...'),
      item: t('youtube.stage.item', 'Lendo o vídeo...'),
      video: t('youtube.stage.video', 'Baixando vídeo'),
      audio: t('youtube.stage.audio', 'Baixando áudio'),
      file: t('youtube.stage.file', 'Baixando arquivo'),
      processing: t('youtube.stage.processing', 'Convertendo e finalizando')
    }[p.stage];
    return (p.totalItems ?? 1) > 1 ? `${p.currentItem}/${p.totalItems} · ${label}` : label;
  };

  // 3:05 or 1:02:09, like the players show it (yt-dlp reports fractions of a second for some sites)
  const formatDuration = (raw?: number | null) => {
    const total = Math.round(Number(raw) || 0);
    if (total <= 0) return '';
    const h = Math.floor(total / 3600);
    const m = Math.floor((total % 3600) / 60);
    const s = String(total % 60).padStart(2, '0');
    return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${s}` : `${m}:${s}`;
  };

  const maxHeight = info && !info.isPlaylist ? info.maxHeight : 0;
  const videoFormats = info && !info.isPlaylist ? info.formats : [];
  const isAudio = preset.startsWith('audio-');
  const canEmbedCover = isAudio ? COVER_FORMATS.includes(preset) : extra.container !== 'webm';

  const segBtn = (active: boolean) =>
    `h-7 px-2.5 rounded-md text-xs font-medium transition-colors ${active ? 'bg-zinc-800 text-zinc-50' : 'text-zinc-400 hover:text-zinc-200'}`;

  return (
    <div className="w-full space-y-6 pb-12">
      <PageHeader
        title={t('youtube.title', 'YouTube & Media Downloader')}
        subtitle={t('youtube.subtitle', 'Baixe vídeos, áudio e playlists do YouTube e de centenas de outros sites, com capa e tags no arquivo.')}
        actions={
          <HelpTip
            title={t('youtube.helpTitle', 'Downloader de Vídeos & Playlists')}
            description={t('youtube.helpDesc', 'Cole o link, busque, escolha a qualidade e baixe. O trabalho é feito no seu PC pelo yt-dlp, que o app mantém atualizado.')}
            sections={[
              { title: t('youtube.helpSection1Title', 'Playlists & Canais'), content: t('youtube.helpSection1Content', 'Ao colar o link de uma playlist, você pode baixar todas as faixas organizadas com numeração (01 - Nome, 02 - Nome).') },
              { title: t('youtube.helpSection2Title', 'Metadados Automáticos'), content: t('youtube.helpSection2Content', 'Embute nome da música, artista, álbum e capa de alta resolução diretamente nas tags do arquivo.') }
            ]}
            buttonLabel={t('youtube.guide', 'Guia')}
          />
        }
      />

      {/* URL */}
      <div className="flex gap-2">
        <div className="relative flex-1">
          <input
            type="text"
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            onKeyDown={(e) => { if (e.key === 'Enter') handleSearch(); }}
            placeholder={t('youtube.placeholder', 'Cole o link do vídeo, Short ou playlist')}
            className="dh-input w-full pr-20 select-text"
          />
          {url && (
            <button
              onClick={() => setUrl('')}
              className="dh-btn dh-btn-ghost dh-btn-sm !h-6 absolute right-1 top-1/2 -translate-y-1/2"
            >
              {t('youtube.clear', 'Limpar')}
            </button>
          )}
        </div>
        <button
          onClick={handleSearch}
          disabled={isSearching || isDownloading || !url.trim()}
          className={`dh-btn shrink-0 ${info ? '' : 'dh-btn-primary'}`}
        >
          {isSearching ? <Loader2 size={14} className="animate-spin" /> : <Search size={14} />}
          <span>{isSearching ? t('youtube.analyzing', 'Analisando...') : t('youtube.search', 'Buscar')}</span>
        </button>
      </div>

      {/* Connection options */}
      <section className="dh-card p-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[12.5px]">
            <span className="text-zinc-400">{t('youtube.engine', 'Motor yt-dlp')}</span>
            <span className="font-mono text-zinc-200">{engine?.version ?? (engine?.busy ? '...' : '--')}</span>
            <button onClick={() => checkEngine(true)} disabled={engine?.busy || isDownloading} className="dh-btn dh-btn-ghost dh-btn-sm">
              <RefreshCw size={14} className={engine?.busy ? 'animate-spin' : ''} />
              <span>{engine?.busy ? t('youtube.engineChecking', 'Verificando...') : t('youtube.engineUpdate', 'Atualizar')}</span>
            </button>
            {(cookiesPath || cookiesFromBrowser) && <span className="dh-tag">{t('youtube.signedIn', 'Usando sua sessão')}</span>}
          </div>
          <button onClick={() => setShowAdvanced(!showAdvanced)} className="dh-btn dh-btn-ghost dh-btn-sm">
            <Sliders size={14} />
            <span>{showAdvanced ? t('youtube.hideOptions', 'Ocultar') : t('youtube.configureCookies', 'Login e conexão')}</span>
          </button>
        </div>

        {showAdvanced && (
          <div className="mt-4 pt-4 border-t border-zinc-800/80 grid grid-cols-1 md:grid-cols-3 gap-6 animate-in">
            <div className="space-y-2">
              <h3 className="dh-label text-zinc-200">{t('youtube.cookieFileTitle', 'Arquivo de Cookies (.txt)')}</h3>
              <p className="dh-help">{t('youtube.cookieFileDesc', 'Importe cookies do youtube.com para acessar vídeos com restrição de idade ou membros.')}</p>
              <div className="flex gap-2 pt-1">
                <button onClick={handlePickCookies} className="dh-btn dh-btn-sm">
                  <Cookie size={14} />
                  <span>{t('youtube.importCookieBtn', 'Importar cookies.txt')}</span>
                </button>
                {cookiesPath && (
                  <button onClick={handleClearCookies} className="dh-btn dh-btn-ghost dh-btn-sm">
                    {t('youtube.clear', 'Limpar')}
                  </button>
                )}
              </div>
              {cookiesPath && <p className="text-[11px] font-mono text-zinc-500 truncate select-text" title={cookiesPath}>{cookiesPath}</p>}
            </div>

            <div className="space-y-2">
              <h3 className="dh-label text-zinc-200">{t('youtube.browserCookiesTitle', 'Ler Cookies do Navegador')}</h3>
              <p className="dh-help">{t('youtube.browserCookiesDesc', 'Usa a sessão aberta no navegador. O Firefox é o que funciona melhor: Chrome, Edge e Brave protegem os cookies contra outros programas.')}</p>
              <select
                value={cookiesFromBrowser}
                onChange={(e) => handleChangeBrowserCookies(e.target.value)}
                className="dh-input w-full"
              >
                <option value="">{t('youtube.browserDisabled', 'Não usar')}</option>
                <option value="chrome">Google Chrome</option>
                <option value="edge">Microsoft Edge</option>
                <option value="brave">Brave Browser</option>
                <option value="firefox">Mozilla Firefox</option>
                <option value="opera">Opera</option>
                <option value="vivaldi">Vivaldi</option>
              </select>
            </div>

            <div className="space-y-2">
              <h3 className="dh-label text-zinc-200">{t('youtube.clientDelayTitle', 'Player Client & Delay')}</h3>
              <p className="dh-help">{t('youtube.clientDelayDesc', 'Identificador de cliente enviado ao YouTube.')}</p>
              <div className="flex gap-2">
                <select
                  value={client}
                  onChange={(e) => handleChangeClient(e.target.value)}
                  className="dh-input flex-1 min-w-0"
                >
                  <option value="">{t('youtube.clientAuto', 'Automático (recomendado)')}</option>
                  <option value="tv">TV</option>
                  <option value="mweb">{t('youtube.clientMweb', 'Web para celular')}</option>
                  <option value="web_safari">Web (Safari)</option>
                  <option value="web_embedded">{t('youtube.clientEmbedded', 'Player incorporado')}</option>
                </select>
                <input
                  type="number"
                  min={0}
                  max={20}
                  value={sleepIntervalSec}
                  onChange={(e) => handleChangeSleep(Number(e.target.value))}
                  placeholder={t('youtube.delayPlaceholder', 'Delay')}
                  title={t('youtube.delayTooltip', 'Delay entre requisições em segundos')}
                  className="dh-input w-16 text-center font-mono"
                />
              </div>
            </div>
          </div>
        )}
      </section>

      {/* Status */}
      {downloadStatus && (
        <div role="status" className={`flex flex-wrap items-center gap-x-3 gap-y-1 text-[12.5px] ${downloadStatus.ok ? 'text-emerald-300' : 'text-red-300'}`}>
          {downloadStatus.ok ? <CheckCircle size={14} className="shrink-0" /> : <AlertCircle size={14} className="shrink-0" />}
          <span className="min-w-0">{downloadStatus.msg}</span>
          {downloadStatus.canShow && (
            <button onClick={showLast} className="dh-btn dh-btn-sm"><FolderOpen size={14} /><span>{t('youtube.showInFolder', 'Mostrar na pasta')}</span></button>
          )}
          {!downloadStatus.ok && !info && url.trim() && !isSearching && (
            <button onClick={handleSearch} className="dh-btn dh-btn-ghost dh-btn-sm">{t('youtube.retry', 'Tentar novamente')}</button>
          )}
          {downloadStatus.hint && <p className="basis-full text-zinc-300">{downloadStatus.hint}</p>}
          {downloadStatus.detail && (
            <details className="basis-full text-zinc-500">
              <summary className="cursor-pointer select-none text-[11.5px]">{t('youtube.errDetail', 'Mensagem técnica')}</summary>
              <p className="mt-1 text-[11.5px] font-mono break-words select-text">{downloadStatus.detail}</p>
            </details>
          )}
        </div>
      )}

      {/* Progress */}
      {progress && (
        <section className="dh-card p-4 space-y-3 animate-fadeIn">
          <div className="flex items-center justify-between gap-3 text-xs">
            <div className="flex items-center gap-2 min-w-0 flex-1">
              {isDownloading && <Loader2 size={14} className="text-zinc-400 animate-spin shrink-0" />}
              <span className="text-zinc-200 truncate">
                {stageLabel(progress)}
              </span>
            </div>
            <div className="flex items-center gap-3 shrink-0 text-[11px] text-zinc-500">
              {progress.totalBytes ? <span className="font-mono">{formatBytes(progress.totalBytes)}</span> : null}
              {progress.speedBps ? <span className="font-mono text-zinc-300">{formatBytes(progress.speedBps)}/s</span> : null}
              {progress.etaSec ? <span>{t('youtube.remaining', 'faltam')} <span className="font-mono text-zinc-300">{formatDuration(progress.etaSec)}</span></span> : null}
              <span className="font-mono text-zinc-100 text-xs">{Math.round(progress.percent)}<span className="text-zinc-500">%</span></span>
              <button onClick={handleCancelDownload} className="dh-btn dh-btn-danger dh-btn-sm">
                {t('youtube.cancelDownload', 'Cancelar')}
              </button>
            </div>
          </div>
          <div className="h-1 w-full bg-zinc-800 rounded-full overflow-hidden" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(progress.percent)}>
            <div
              className="h-full bg-blue-400 rounded-full transition-[width] duration-200 ease-out"
              style={{ width: `${Math.max(2, progress.percent)}%` }}
            />
          </div>
        </section>
      )}

      {/* Loading skeleton */}
      {isSearching && !info && (
        <section className="dh-card p-5 grid grid-cols-1 md:grid-cols-12 gap-6" aria-hidden>
          <div className="md:col-span-4 aspect-video rounded-lg bg-zinc-900 animate-pulse" />
          <div className="md:col-span-8 space-y-3">
            <div className="h-4 w-3/4 rounded bg-zinc-900 animate-pulse" />
            <div className="h-3 w-1/3 rounded bg-zinc-900 animate-pulse" />
            <div className="grid grid-cols-2 sm:grid-cols-3 gap-2 pt-3">
              {[0, 1, 2, 3, 4, 5].map((i) => <div key={i} className="h-12 rounded-lg bg-zinc-900 animate-pulse" />)}
            </div>
          </div>
        </section>
      )}

      {/* Result */}
      {info && (
        <section className="dh-card p-5 space-y-6 animate-in">
          {info.isPlaylist && (
            <div className="flex flex-wrap items-center justify-between gap-4 pb-5 border-b border-zinc-800/80">
              <div className="flex items-center gap-3 min-w-0">
                <ListMusic size={18} className="text-zinc-400 shrink-0" />
                <div className="min-w-0">
                  <div className="text-[11px] text-zinc-500">
                    {t('youtube.playlistDetected', 'Playlist Detectada')} · <span className="font-mono text-zinc-300">{info.itemCount}</span> {t('youtube.tracksAvailable', 'faixas disponíveis')}
                  </div>
                  <h3 className="dh-section-title truncate mt-0.5">{info.title}</h3>
                </div>
              </div>
              <div className="flex items-center gap-1 p-0.5 rounded-lg border border-zinc-800">
                <button onClick={() => setDownloadEntirePlaylist(true)} aria-pressed={downloadEntirePlaylist} className={segBtn(downloadEntirePlaylist)}>
                  {t('youtube.downloadEntirePlaylist', 'Baixar Playlist Inteira')} (<span className="font-mono">{info.itemCount}</span>)
                </button>
                <button onClick={() => setDownloadEntirePlaylist(false)} aria-pressed={!downloadEntirePlaylist} className={segBtn(!downloadEntirePlaylist)}>
                  {t('youtube.downloadFirstOnly', 'Apenas 1º Vídeo')}
                </button>
              </div>
            </div>
          )}

          <div className="grid grid-cols-1 md:grid-cols-12 gap-6">
            <div className="md:col-span-4 relative rounded-lg overflow-hidden border border-zinc-800 bg-zinc-950 aspect-video flex items-center justify-center">
              {info.thumbnail ? (
                <img src={info.thumbnail} alt={info.title} className="w-full h-full object-cover" />
              ) : (
                <div className="flex flex-col items-center justify-center text-zinc-500">
                  <ListMusic size={20} />
                  <span className="text-xs mt-2">{t('youtube.playlistCover', 'Capa da Playlist')}</span>
                </div>
              )}
              {!info.isPlaylist && info.duration > 0 && (
                <div className="absolute bottom-2 right-2 px-1.5 py-0.5 rounded bg-black/80 text-zinc-100 text-[11px] font-mono flex items-center gap-1">
                  <Clock size={11} />
                  {formatDuration(info.duration)}
                </div>
              )}
            </div>

            <div className="md:col-span-8 flex flex-col justify-between gap-4">
              <div>
                <h2 className="text-[15px] font-semibold text-zinc-100 line-clamp-2 leading-snug mb-1 select-text">{info.title}</h2>
                <div className="flex flex-wrap items-center gap-3 text-xs text-zinc-500">
                  <span className="text-zinc-300">{info.author}</span>
                  {!info.isPlaylist && info.viewCount > 0 && (
                    <span className="flex items-center gap-1">
                      <Eye size={14} />
                      <span className="font-mono text-zinc-300">{info.viewCount.toLocaleString(language)}</span> {t('youtube.views', 'visualizações')}
                    </span>
                  )}
                  {info.isPlaylist && (
                    <span><span className="font-mono text-zinc-300">{info.itemCount}</span> {t('youtube.songsVideos', 'músicas / vídeos')}</span>
                  )}
                </div>
              </div>

              <div className="space-y-2">
                {([
                  { key: 'video', icon: <Video size={14} />, title: t('youtube.video', 'Vídeo'), items: VIDEO_PRESETS.map((p) => ({ ...p, disabled: maxHeight > 0 && p.height > maxHeight })) },
                  { key: 'audio', icon: <Music size={14} />, title: t('youtube.audio', 'Só áudio'), items: AUDIO_PRESETS.map((p) => ({ ...p, disabled: false })) }
                ]).map((group) => (
                  <div key={group.key} className="flex flex-wrap items-center gap-2" role="radiogroup" aria-label={group.title}>
                    <span className="flex items-center gap-1.5 w-24 shrink-0 text-[12.5px] text-zinc-400">{group.icon}{group.title}</span>
                    {group.items.map((o) => (
                      <button
                        key={o.id}
                        role="radio"
                        aria-checked={preset === o.id}
                        disabled={o.disabled}
                        title={o.disabled ? t('youtube.overMax', 'Este vídeo não tem essa resolução') : undefined}
                        onClick={() => setPreset(o.id)}
                        className={`h-8 px-3 rounded-lg border text-xs font-medium transition-colors disabled:opacity-40 disabled:cursor-not-allowed ${
                          preset === o.id ? 'border-blue-400/70 bg-zinc-800/60 text-zinc-50' : 'border-zinc-800 text-zinc-300 enabled:hover:border-zinc-700 enabled:hover:text-zinc-100'
                        }`}
                      >
                        {o.label}
                      </button>
                    ))}
                  </div>
                ))}
                <p className="dh-help">
                  {preset === 'audio-flac' || preset === 'audio-wav'
                    ? t('youtube.losslessNote', 'O áudio original do site já é comprimido: FLAC e WAV evitam uma nova perda na conversão, mas não melhoram o som e ocupam bem mais espaço.')
                    : preset === 'audio-m4a' || preset === 'audio-opus'
                      ? t('youtube.nativeNote', 'Formato em que o site já guarda o áudio. Quando existe no vídeo, é copiado sem converter.')
                      : preset === 'audio-mp3'
                        ? t('youtube.mp3Note', 'Toca em qualquer aparelho.')
                        : t('youtube.videoNote', 'Baixa a melhor qualidade até a resolução escolhida.')}
                </p>
              </div>

              <div className="flex flex-wrap items-center gap-5 text-[12.5px] text-zinc-300">
                <label className="flex items-center gap-2 cursor-pointer select-none">
                  <input type="checkbox" checked={embedThumbnail && canEmbedCover} disabled={!canEmbedCover} onChange={(e) => setEmbedThumbnail(e.target.checked)} />
                  <ImageIcon size={14} className="text-zinc-500" />
                  <span>{t('youtube.embedThumbnail', 'Capa no arquivo')}</span>
                </label>
                <label className="flex items-center gap-2 cursor-pointer select-none">
                  <input type="checkbox" checked={embedMetadata} onChange={(e) => setEmbedMetadata(e.target.checked)} />
                  <Tag size={14} className="text-zinc-500" />
                  <span>{t('youtube.embedMetadata', 'Título, autor e outras tags')}</span>
                </label>
              </div>

              <details className="rounded-lg border border-zinc-800/80 px-3 py-2">
                <summary className="cursor-pointer select-none text-[12.5px] text-zinc-300">{t('ytx.more', 'Mais opções: formato, legendas, SponsorBlock, capítulos, trecho')}</summary>
                <div className="mt-3 grid gap-4 md:grid-cols-2 text-[12.5px] text-zinc-300">
                  <label className="flex items-center gap-2">
                    <span className="w-28 shrink-0 text-zinc-400">{t('ytx.container', 'Contêiner')}</span>
                    <select className="dh-input" value={extra.container} onChange={(e) => patchExtra({ container: e.target.value as VideoExtraOptions['container'] })}>
                      <option value="mp4">MP4</option><option value="mkv">MKV</option><option value="webm">WebM</option>
                    </select>
                  </label>
                  <label className="flex items-center gap-2">
                    <span className="w-28 shrink-0 text-zinc-400">{t('ytx.codec', 'Codec de vídeo')}</span>
                    <select className="dh-input min-w-0" value={extra.codec} onChange={(e) => patchExtra({ codec: e.target.value as VideoExtraOptions['codec'] })}>
                      <option value="best">{t('ytx.codec.best', 'Melhor disponível')}</option>
                      <option value="h264">{t('ytx.codec.h264', 'H.264 (toca em tudo: TV, editores, WhatsApp)')}</option>
                      <option value="av1">{t('ytx.codec.av1', 'AV1 (menor e mais nítido, exige PC recente)')}</option>
                    </select>
                  </label>

                  <div className="space-y-1.5">
                    <label className="flex items-center gap-2 cursor-pointer select-none">
                      <input type="checkbox" checked={extra.subtitles} onChange={(e) => patchExtra({ subtitles: e.target.checked })} />
                      <span>{t('ytx.subs', 'Baixar e embutir legendas')}</span>
                    </label>
                    {extra.subtitles && (
                      <div className="flex flex-wrap items-center gap-3 pl-6">
                        <input className="dh-input w-40 font-mono" value={extra.subLangs} onChange={(e) => patchExtra({ subLangs: e.target.value })} title={t('ytx.subLangsHelp', 'Idiomas separados por vírgula: pt.*, en.*, es')} />
                        <label className="flex items-center gap-2 cursor-pointer select-none">
                          <input type="checkbox" checked={extra.autoSubs} onChange={(e) => patchExtra({ autoSubs: e.target.checked })} />
                          <span>{t('ytx.autoSubs', 'Incluir legendas automáticas')}</span>
                        </label>
                      </div>
                    )}
                  </div>
                  <label className="flex items-center gap-2">
                    <span className="w-28 shrink-0 text-zinc-400">{t('ytx.chapters', 'Capítulos')}</span>
                    <select className="dh-input" value={extra.chapters} onChange={(e) => patchExtra({ chapters: e.target.value as VideoExtraOptions['chapters'] })}>
                      <option value="">{t('ytx.chapters.none', 'Ignorar')}</option>
                      <option value="embed">{t('ytx.chapters.embed', 'Embutir no arquivo')}</option>
                      <option value="split">{t('ytx.chapters.split', 'Um arquivo por capítulo')}</option>
                    </select>
                  </label>

                  <div className="md:col-span-2 space-y-1.5">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="text-zinc-400">SponsorBlock</span>
                      <select className="dh-input" value={extra.sponsorMode} onChange={(e) => patchExtra({ sponsorMode: e.target.value as VideoExtraOptions['sponsorMode'] })}>
                        <option value="remove">{t('ytx.sb.remove', 'Cortar do vídeo')}</option>
                        <option value="mark">{t('ytx.sb.mark', 'Só marcar como capítulo')}</option>
                      </select>
                    </div>
                    <div className="flex flex-wrap gap-1.5">
                      {SPONSOR_CATEGORIES.map((c) => (
                        <button key={c} type="button" onClick={() => toggleSponsor(c)}
                          className={`px-2 py-0.5 rounded-md border text-[11.5px] ${extra.sponsorBlock.includes(c) ? 'border-blue-400/70 text-zinc-50 bg-zinc-800/60' : 'border-zinc-800 text-zinc-400 hover:border-zinc-700'}`}>
                          {t(`ytx.sb.${c}`, c)}
                        </button>
                      ))}
                    </div>
                  </div>

                  <div className="flex items-center gap-2">
                    <span className="w-28 shrink-0 text-zinc-400">{t('ytx.trim', 'Trecho')}</span>
                    <input className="dh-input w-24 font-mono" placeholder="0:00" value={extra.trimStart} onChange={(e) => patchExtra({ trimStart: e.target.value })} aria-label={t('ytx.trimStart', 'Início')} />
                    <span className="text-zinc-500">→</span>
                    <input className="dh-input w-24 font-mono" placeholder={t('ytx.trimEndPh', 'fim')} value={extra.trimEnd} onChange={(e) => patchExtra({ trimEnd: e.target.value })} aria-label={t('ytx.trimEnd', 'Fim')} />
                  </div>
                  <label className="flex items-center gap-2">
                    <span className="w-28 shrink-0 text-zinc-400">{t('ytx.rate', 'Limite de banda')}</span>
                    <input className="dh-input w-24 font-mono" placeholder={t('ytx.ratePh', 'sem limite')} value={extra.rateLimit} onChange={(e) => patchExtra({ rateLimit: e.target.value })} title={t('ytx.rateHelp', 'Ex.: 5M = 5 MB/s, 800K = 800 KB/s')} />
                  </label>
                  {info.isPlaylist && downloadEntirePlaylist && (
                    <label className="flex items-center gap-2">
                      <span className="w-28 shrink-0 text-zinc-400">{t('ytx.items', 'Itens da playlist')}</span>
                      <input className="dh-input w-40 font-mono" placeholder="1-10,15,20-" value={extra.playlistItems} onChange={(e) => patchExtra({ playlistItems: e.target.value })} />
                    </label>
                  )}

                  <div className="md:col-span-2 flex flex-wrap gap-5">
                    <label className="flex items-center gap-2 cursor-pointer select-none" title={t('ytx.skipHelp', 'Guarda o que já foi baixado e pula na próxima vez (ótimo para playlists e canais)')}>
                      <input type="checkbox" checked={extra.skipDownloaded} onChange={(e) => patchExtra({ skipDownloaded: e.target.checked })} />
                      <span>{t('ytx.skip', 'Pular o que já baixei')}</span>
                    </label>
                    <label className="flex items-center gap-2 cursor-pointer select-none">
                      <input type="checkbox" checked={extra.writeThumbnail} onChange={(e) => patchExtra({ writeThumbnail: e.target.checked })} />
                      <span>{t('ytx.thumbFile', 'Salvar capa como .jpg')}</span>
                    </label>
                    <label className="flex items-center gap-2 cursor-pointer select-none">
                      <input type="checkbox" checked={extra.writeDescription} onChange={(e) => patchExtra({ writeDescription: e.target.checked })} />
                      <span>{t('ytx.desc', 'Salvar descrição em .txt')}</span>
                    </label>
                  </div>
                </div>
              </details>


              <div className="flex flex-wrap items-center justify-between gap-3 pt-4 border-t border-zinc-800/80">
                <div className="flex items-center gap-2 min-w-0">
                  {!info.isPlaylist && videoFormats.length > 0 && (
                    <select
                      value={preset === 'custom' ? customFormatId : ''}
                      onChange={(e) => {
                        if (e.target.value) {
                          setPreset('custom');
                          setCustomFormatId(e.target.value);
                        }
                      }}
                      className="dh-input max-w-xs truncate font-mono text-xs"
                    >
                      <option value="">{t('youtube.customFormatOption', 'Ou um formato exato')}</option>
                      {videoFormats.map((f) => (
                        <option key={f.id} value={f.id}>
                          {[f.ext?.toUpperCase(), f.resolution, f.fps ? `${Math.round(f.fps)} fps` : '', f.vcodec?.split('.')[0], formatBytes(f.filesize)].filter(Boolean).join(' · ')}
                        </option>
                      ))}
                    </select>
                  )}
                </div>

                <button
                  onClick={handleDownload}
                  disabled={isDownloading || (preset === 'custom' && !customFormatId)}
                  className="dh-btn dh-btn-primary shrink-0"
                >
                  {isDownloading ? <Loader2 size={14} className="animate-spin" /> : <Download size={14} />}
                  <span>{isDownloading ? t('youtube.downloadingBtn', 'Baixando...') : (info.isPlaylist && downloadEntirePlaylist ? t('youtube.downloadPlaylistBtn', 'Baixar playlist') : t('youtube.downloadNow', 'Baixar'))}</span>
                </button>
              </div>
            </div>
          </div>

          {info.isPlaylist && Array.isArray(info.entries) && info.entries.length > 0 && (
            <div className="pt-5 border-t border-zinc-800/80 space-y-2">
              <div className="flex flex-wrap items-baseline justify-between gap-2">
                <h3 className="dh-section-title">
                  {t('youtube.playlistTracksList', 'Lista de Faixas na Playlist')} <span className="font-mono text-zinc-500 font-normal">{info.entries.length}</span>
                </h3>
                <span className="dh-help">{t('youtube.subfolderNotice', 'Serão organizadas em subpasta dedicada')}</span>
              </div>
              <div className="max-h-56 overflow-y-auto custom-scrollbar divide-y divide-zinc-800/80 border-y border-zinc-800/80">
                {info.entries.map((entry, idx) => (
                  <div key={idx} className="flex items-center justify-between gap-3 py-2 pr-1 text-xs">
                    <div className="flex items-center gap-3 min-w-0">
                      <span className="font-mono text-zinc-500 text-[11px] w-5 text-right shrink-0">
                        {String(idx + 1).padStart(2, '0')}
                      </span>
                      <span className="text-zinc-200 truncate">{entry.title}</span>
                    </div>
                    {entry.duration > 0 && (
                      <span className="font-mono text-zinc-500 text-[11px] shrink-0">{formatDuration(entry.duration)}</span>
                    )}
                  </div>
                ))}
              </div>
            </div>
          )}
        </section>
      )}
    </div>
  );
};

export default YoutubeDownloader;
