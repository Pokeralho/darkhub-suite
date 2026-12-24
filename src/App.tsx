import React, { Suspense, lazy, useEffect, useRef, useState } from 'react';
import Layout from './layouts/MainLayout';
import { I18nProvider, useI18n } from './i18n/I18nProvider';
import { startActivityLog } from './hooks/useRecentActivity';
import UpdaterOverlay from './components/UpdaterOverlay';
import HubApproval from './components/hub/HubApproval';
import ErrorBoundary from './components/ErrorBoundary';
import { withNamespace } from './i18n/store';

// Every page is a separate chunk: only the shell (layout, i18n, updater) is in the startup bundle.
const Dashboard = lazy(() => import('./pages/Dashboard'));
const ExtensionPage = lazy(() => import('./pages/ExtensionPage'));
const Optimizer = lazy(() => import('./pages/Optimizer'));
const SystemMonitor = lazy(() => import('./pages/SystemMonitor'));
const FileConverter = lazy(() => import('./pages/FileConverter'));
const YoutubeDownloader = lazy(() => import('./pages/YoutubeDownloader'));
const ImageTextExtractor = lazy(() => import('./pages/ImageTextExtractor'));
const AdvancedSecurity = lazy(() => import('./pages/AdvancedSecurity'));
const Realtime = lazy(() => import('./pages/Realtime'));
const Share = lazy(() => import('./pages/Share'));
const PasswordManager = lazy(() => import('./pages/PasswordManager'));
const MetaDataEditor = lazy(() => import('./pages/MetaDataEditor'));
const TextEditor = lazy(() => import('./pages/TextEditor'));
const TextSummarizer = lazy(() => import('./pages/TextSummarizer'));
const AutoClicker = lazy(() => import('./pages/AutoClicker'));
const UltraLowLatency = lazy(() => import('./pages/UltraLowLatency'));
const Library = lazy(() => import('./pages/Library'));
const SettingsPage = lazy(() => import('./pages/Settings'));
const LuluFlix = lazy(() => import('./pages/LuluFlix'));
const Juuzou = lazy(() => import('./pages/Juuzou'));
const Decryption = lazy(() => import('./pages/Decryption'));
const NetworkTools = lazy(() => import('./pages/NetworkTools'));
const DevTools = lazy(() => import('./pages/DevTools'));
const OptiScalerManager = lazy(() => import('./pages/OptiScalerManager'));
const Dlss5Manager = lazy(() => import('./pages/Dlss5Manager'));
const Downloads = lazy(() => import('./pages/Downloads'));
const SetupHub = lazy(() => import('./pages/SetupHub'));
const DllInjector = lazy(() => import('./pages/DllInjector'));
const FramePacer = lazy(() => import('./pages/FramePacer'));
const Home = lazy(() => import('./pages/Home'));
const SpaceSniffer = lazy(() => import('./pages/SpaceSniffer'));
const DiskRescue = lazy(withNamespace('recovery', () => import('./pages/DiskRescue')));
const Cleaner = lazy(() => import('./pages/Cleaner'));
const Maintenance = lazy(() => import('./pages/Maintenance'));
const UsbControl = lazy(() => import('./pages/UsbControl'));
const SshClient = lazy(withNamespace('ssh', () => import('./pages/SshClient')));
const Kakugan = lazy(() => import('./pages/Kakugan'));
const OverlayEditor = lazy(() => import('./pages/OverlayEditor'));
const Presets = lazy(() => import('./pages/Presets'));
const StartupManager = lazy(() => import('./pages/StartupManager'));
const Benchmark = lazy(() => import('./pages/Benchmark'));
const GpuBench = lazy(() => import('./pages/GpuBench'));
const GameOverlay = lazy(() => import('./pages/GameOverlay'));
const SaveBackup = lazy(() => import('./pages/SaveBackup'));
// Dev-only IPC trace panel (tree-shaken out of production builds).
const DevTracePanel = import.meta.env.DEV ? lazy(() => import('./components/DevTracePanel')) : null;
const IconSheet = import.meta.env.DEV ? lazy(() => import('./components/icons/IconSheet')) : null;

// The page lives in the URL hash (#optimizer): reload / `npm run dev -- --page=x` open straight on a screen.
const pageFromHash = () => (typeof window !== 'undefined' ? window.location.hash.replace(/^#/, '').replace(/[^\w-]/g, '') : '') || 'home';
const DarkOSCenter = lazy(() => import('./pages/DarkOSCenter'));
const DriverCenter = lazy(() => import('./pages/DriverCenter'));
const PowerShellTools = lazy(withNamespace('psTools', () => import('./pages/PowerShellTools')));

const PageLoading = () => {
  const { t } = useI18n();
  return (
  // Skeleton shaped like a page header + content (no spinner): the layout does not jump when the chunk lands.
  <div role="status" aria-live="polite" aria-label={t('common.loading', 'Carregando...')} className="space-y-6 animate-pulse motion-reduce:animate-none">
    <div className="space-y-2">
      <div className="h-5 w-48 rounded bg-zinc-900" />
      <div className="h-3 w-80 max-w-full rounded bg-zinc-900/70" />
    </div>
    <div className="grid grid-cols-1 lg:grid-cols-3 gap-3">
      <div className="h-28 rounded-lg bg-zinc-900/70 lg:col-span-2" />
      <div className="h-28 rounded-lg bg-zinc-900/70" />
    </div>
    <div className="h-40 rounded-lg bg-zinc-900/50" />
  </div>
  );
};

const App = () => {
  const [currentPage, setCurrentPage] = useState(pageFromHash);

  useEffect(() => {
    if (window.location.hash.replace(/^#/, '') !== currentPage) window.history.replaceState(null, '', `#${currentPage}`);
  }, [currentPage]);

  // games opened and closed are recorded on every screen, not only while the Dashboard is open
  useEffect(() => startActivityLog(), []);

  // screenshot shutter sound, wherever the user is (the window may be in the tray)
  useEffect(() => window.darkhub?.share?.onEvent?.((m: any) => { if (m?.type === 'screenshot' && m.sound) void import('./lib/shutterSound').then((x) => x.playShutter()); }), []);

  // darkhub:// links from hub.darkhub.ink open the package on the Presets page (which reads the link itself)
  useEffect(() => window.darkhub?.hub?.onEvent?.((m) => { if (m.type === 'open') setCurrentPage('presets'); }), []);
  useEffect(() => { window.darkhub?.hub?.pendingLink?.({ peek: true }).then((r) => { if (r?.link) setCurrentPage('presets'); }); }, []);

  useEffect(() => {
    const onHash = () => { const p = pageFromHash(); setCurrentPage((cur) => (cur === p ? cur : p)); };
    window.addEventListener('hashchange', onHash);
    return () => window.removeEventListener('hashchange', onHash);
  }, []);

  // Errors stay on this PC: they go to the console and the local log, never anywhere else.
  const reportRenderError = (error: Error, componentStack?: string | null) => {
    console.error('Render error', error, componentStack ?? '')
  }

  const renderPage = () => {
    switch (currentPage) {
      case 'home':
        return <Home onNavigate={(p: string) => setCurrentPage(p)} />;
      case 'dashboard':
        return <Dashboard onNavigate={(p: string) => setCurrentPage(p)} />;
      case 'optimizer':
        return <Optimizer onNavigate={(p: string) => setCurrentPage(p)} />;
      case 'darkos':
        return <DarkOSCenter onNavigate={(p: string) => setCurrentPage(p)} />;
      case 'driver':
        return <DriverCenter />;
      case 'powershell':
        return <PowerShellTools />;
      case 'monitor':
        return <SystemMonitor />;
      case 'realtime':
        return <Realtime />;
      case 'share':
        return <Share />;
      case 'security':
        return <AdvancedSecurity />;
      case 'passwords':
        return <PasswordManager />;
      case 'converter':
        return <FileConverter />;
      case 'youtube':
        return <YoutubeDownloader />;
      case 'ocr':
        return <ImageTextExtractor />;
      case 'metadata':
        return <MetaDataEditor />;
      case 'texteditor':
        return <TextEditor />;
      case 'summarizer':
        return <TextSummarizer />;
      case 'autoclicker':
        return <AutoClicker />;
      case 'ultra-latency':
        return <UltraLowLatency />;
      case 'library':
        return <Library />;
      case 'darkpacer':
      case 'framepacer':
        return <FramePacer />;
      case 'optiscaler':
        return <OptiScalerManager onNavigate={(p: string) => setCurrentPage(p)} />;
      case 'dlss5':
        return <Dlss5Manager />;
      case 'downloads':
        return <Downloads />;
      case 'luluflix':
        return <LuluFlix />;
      case 'juuzou':
        return <Juuzou />;
      case 'decryption':
        return <Decryption />;
      case 'networktools':
        return <NetworkTools />;
      case 'devtools':
        return <DevTools />;
      case 'setuphub':
        return <SetupHub onNavigate={(p: string) => setCurrentPage(p)} />;
      case 'spacesniffer':
        return <SpaceSniffer />;
      case 'disk-rescue':
        return <DiskRescue />;
      case 'cleaner':
        return <Cleaner />;
      case 'dll-injector':
        return <DllInjector />;
      case 'dev-icons':
        if (IconSheet) return <IconSheet />;
        return <Home onNavigate={(p: string) => setCurrentPage(p)} />;
      case 'savebackup':
        return <SaveBackup />;
      case 'overlay':
        return <GameOverlay onNavigate={(p: string) => setCurrentPage(p)} />;
      case 'benchmark':
        return <Benchmark />;
      case 'gpubench':
        return <GpuBench />;
      case 'startup':
        return <StartupManager />;
      case 'usb':
        return <UsbControl />;
      case 'ssh':
        return <SshClient />;
      case 'kakugan':
        return <Kakugan />;
      case 'presets':
        return <Presets />;
      case 'overlay-editor':
        return <OverlayEditor onNavigate={(p: string) => setCurrentPage(p)} />;
      case 'maintenance':
        return <Maintenance />;
      case 'settings':
        return <SettingsPage />;
      default:
        if (currentPage.startsWith('ext__')) return <ExtensionPage page={currentPage} onNavigate={(p: string) => setCurrentPage(p)} />;
        return <Home onNavigate={(p: string) => setCurrentPage(p)} />;
    }
  };

  return (
    <I18nProvider>
      <Layout currentPage={currentPage} setCurrentPage={setCurrentPage}>
        {/* One boundary per route (keyed by page): a crash in one module never takes down the shell, and
            navigating away clears the error. Suspense sits inside so chunk-load failures are caught too. */}
        <ErrorBoundary key={currentPage} onError={reportRenderError} onNavigateHome={currentPage === 'home' ? undefined : () => setCurrentPage('home')}>
          <Suspense fallback={<PageLoading />}>
            <div className="dh-page">{renderPage()}</div>
          </Suspense>
        </ErrorBoundary>
        <ErrorBoundary silent onError={reportRenderError}>
          <UpdaterOverlay />
          <HubApproval />
        </ErrorBoundary>
        {DevTracePanel && (
          <ErrorBoundary silent>
            <Suspense fallback={null}><DevTracePanel currentPage={currentPage} /></Suspense>
          </ErrorBoundary>
        )}
      </Layout>
    </I18nProvider>
  );
};

export default App;
