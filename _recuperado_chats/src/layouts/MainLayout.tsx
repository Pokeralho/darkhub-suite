import React from 'react';
import { APP_VERSION_LABEL } from '../appVersion';
import {
  Home as HomeIcon, LayoutGrid, Zap, Monitor, FileText, Settings,
  PlaySquare, ScanText, ShieldAlert, Lock, Image as ImageIcon,
  Edit3, MousePointerClick, LibraryBig, Gamepad2, Film,
  Download, Fingerprint, Network, Code, ChevronLeft, ChevronRight,
  Cpu, Crosshair, Activity, Flame, Sparkles, Minus, Square, X, LifeBuoy,
  MonitorCog, Terminal
} from 'lucide-react';
import { useI18n } from '../i18n/I18nProvider';

const GuardianWidget = React.lazy(() => import('../components/GuardianWidget'));

interface MainLayoutProps {
  children: React.ReactNode;
  currentPage: string;
  setCurrentPage: (page: string) => void;
}

interface NavSection {
  category: string;
  items: {
    id: string;
    label: string;
    icon: React.ComponentType<{ size?: number; className?: string }>;
    badge?: string;
  }[];
}

const MainLayout: React.FC<MainLayoutProps> = ({ children, currentPage, setCurrentPage }) => {
  const { t } = useI18n();
  const [collapsed, setCollapsed] = React.useState<boolean>(() => {
    try {
      return globalThis.localStorage?.getItem('darkhub.sidebarCollapsed') === '1'
    } catch {
      return false
    }
  });
  const [showGuardian, setShowGuardian] = React.useState(false);
  const [pgeBusy, setPgeBusy] = React.useState(false);
  const [pgeStatus, setPgeStatus] = React.useState<{ ok: boolean; message: string } | null>(null);
  const [isDarkOS, setIsDarkOS] = React.useState(false);
  const mainRef = React.useRef<HTMLElement>(null);
  const navRef = React.useRef<HTMLElement>(null);

  // <main> is the scroll container shared by every page: start each page at the top instead of
  // inheriting the previous page's scroll offset.
  React.useEffect(() => {
    if (mainRef.current) mainRef.current.scrollTop = 0;
  }, [currentPage]);

  React.useEffect(() => {
    // Cheap check (file existence in main process); no PowerShell is spawned.
    window.darkhub?.darkos?.isDarkOS?.().then((r) => setIsDarkOS(Boolean(r?.isDarkOS))).catch(() => {});
  }, []);

  React.useEffect(() => {
    try {
      globalThis.localStorage?.setItem('darkhub.sidebarCollapsed', collapsed ? '1' : '0')
    } catch {}
  }, [collapsed]);

  React.useEffect(() => {
    const id = window.setTimeout(() => setShowGuardian(true), 1200);
    return () => window.clearTimeout(id);
  }, []);

  const navSections: NavSection[] = [
    {
      category: t('nav.cat.overview', 'Overview'),
      items: [
        { id: 'home', label: t('nav.home', 'Home'), icon: HomeIcon },
        { id: 'dashboard', label: t('nav.dashboard', 'Dashboard'), icon: LayoutGrid },
        // Always listed: on DarkOS it is the management/recovery center; elsewhere it shows an
        // explanatory empty state (nothing can run, the main process refuses without manifest.json).
        { id: 'darkos', label: t('nav.darkos', 'DarkOS'), icon: LifeBuoy, badge: isDarkOS ? 'ON' : undefined }
      ]
    },
    {
      category: t('nav.cat.gaming', 'Gaming & Performance'),
      items: [
        { id: 'darkpacer', label: t('nav.darkpacer', 'DarkPacer (FPS Lock)'), icon: Activity, badge: 'DXGI' },
        { id: 'optiscaler', label: t('nav.optiscaler', 'OptiScaler Manager'), icon: Cpu },
        { id: 'dlss5', label: t('nav.dlss5', 'DLSS 5 Manager'), icon: Sparkles, badge: 'EXP' },
        { id: 'pge-portable', label: 'PGE Portable', icon: Gamepad2 },
        { id: 'optimizer', label: t('nav.optimizer', 'System Optimizer'), icon: Zap },
        { id: 'ultra-latency', label: t('nav.ultralatency', 'Ultra Low Latency'), icon: Flame },
        { id: 'dll-injector', label: t('nav.dllinjector', 'DLL Injector'), icon: Crosshair }
      ]
    },
    {
      category: t('nav.cat.diagnostics', 'Diagnostics & Hardware'),
      items: [
        { id: 'monitor', label: t('nav.monitor', 'System Monitor'), icon: Monitor },
        { id: 'driver', label: t('nav.driver', 'Driver Center'), icon: MonitorCog },
        { id: 'networktools', label: t('nav.networktools', 'Network & Latency'), icon: Network },
        { id: 'setuphub', label: t('nav.setuphub', 'Post-Install Hub'), icon: Zap }
      ]
    },
    {
      category: t('nav.cat.utilities', 'Utilities & Tools'),
      items: [
        { id: 'library', label: t('nav.library', 'Library'), icon: LibraryBig },
        { id: 'security', label: t('nav.security', 'Advanced Security'), icon: ShieldAlert },
        { id: 'passwords', label: t('nav.passwords', 'Password Vault'), icon: Lock },
        { id: 'decryption', label: t('nav.decryption', 'Decryption'), icon: Fingerprint },
        { id: 'converter', label: t('nav.converter', 'File Converter'), icon: FileText },
        { id: 'downloads', label: t('nav.downloads', 'Download Manager'), icon: Download },
        { id: 'youtube', label: t('nav.youtube', 'Video Downloader'), icon: PlaySquare },
        { id: 'ocr', label: t('nav.ocr', 'Image OCR'), icon: ScanText },
        { id: 'metadata', label: t('nav.metadata', 'EXIF Editor'), icon: ImageIcon },
        { id: 'texteditor', label: t('nav.texteditor', 'Text Editor'), icon: Edit3 },
        { id: 'summarizer', label: t('nav.summarizer', 'Summarizer'), icon: Sparkles },
        { id: 'autoclicker', label: t('nav.autoclicker', 'AutoClicker'), icon: MousePointerClick },
        { id: 'devtools', label: t('nav.devtools', 'Developer Tools'), icon: Code },
        { id: 'powershell', label: t('nav.powershell', 'PowerShell Tools'), icon: Terminal },
        { id: 'luluflix', label: t('nav.luluflix', 'LuluFlix'), icon: Film },
        { id: 'juuzou', label: t('nav.juuzou', 'Juuzou'), icon: Download }
      ]
    }
  ];

  const handleMenuClick = async (id: string) => {
    if (id === 'pge-portable') {
      setPgeBusy(true);
      setPgeStatus(null);
      try {
        const res = await window.darkhub?.pge?.openPortable?.();
        if (res?.ok) {
          setPgeStatus({ ok: true, message: t('nav.pge.opened', 'Launcher PGE aberto!') });
        } else {
          setPgeStatus({ ok: false, message: res?.error ?? t('nav.pge.failed', 'Falha ao abrir PGE.') });
        }
      } catch (err: any) {
        setPgeStatus({ ok: false, message: err?.message ?? String(err) });
      } finally {
        setPgeBusy(false);
        window.setTimeout(() => setPgeStatus(null), 3500);
      }
      return;
    }
    setCurrentPage(id);
  };

  // Up/Down/Home/End move focus between sidebar entries (Tab still works as usual).
  const handleNavKeyDown = (e: React.KeyboardEvent<HTMLElement>) => {
    if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(e.key)) return;
    const items = Array.from(navRef.current?.querySelectorAll<HTMLButtonElement>('button[data-nav-item]:not(:disabled)') ?? []);
    if (!items.length) return;
    const idx = items.indexOf(document.activeElement as HTMLButtonElement);
    let next = 0;
    if (e.key === 'End') next = items.length - 1;
    else if (e.key === 'ArrowDown') next = idx < 0 ? 0 : (idx + 1) % items.length;
    else if (e.key === 'ArrowUp') next = idx <= 0 ? items.length - 1 : idx - 1;
    e.preventDefault();
    items[next]?.focus();
  };

  const focusRing = 'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500/60 focus-visible:ring-inset';

  return (
    <div className="flex flex-col h-screen w-screen overflow-hidden bg-zinc-950 text-zinc-100 antialiased select-none">
      <div className="h-8 bg-zinc-950 border-b border-zinc-800/80 flex items-center justify-between px-3 select-none drag-region shrink-0 text-xs text-zinc-400">
        <div className="flex items-center gap-2 no-drag">
          <span className="font-semibold text-zinc-200 tracking-tight flex items-center gap-1.5 text-xs">
            <span className="w-1.5 h-1.5 rounded-full bg-blue-500" />
            DarkHub Suite
          </span>
          <span className="text-[10px] text-zinc-500 font-mono">{APP_VERSION_LABEL}</span>
        </div>

        <div className="flex-1 h-full drag-region" />

        <div className="flex items-center no-drag -mr-3 h-full">
          <button
            onClick={() => window.darkhub?.window?.minimize?.()}
            title={t('window.minimize', 'Minimizar')}
            aria-label={t('window.minimize', 'Minimizar')}
            className={`h-full px-3.5 flex items-center justify-center hover:bg-zinc-800 text-zinc-400 hover:text-zinc-100 transition-colors ${focusRing}`}
          >
            <Minus size={13} />
          </button>
          <button
            onClick={() => window.darkhub?.window?.maximize?.()}
            title={t('window.maximize', 'Maximizar')}
            aria-label={t('window.maximize', 'Maximizar')}
            className={`h-full px-3.5 flex items-center justify-center hover:bg-zinc-800 text-zinc-400 hover:text-zinc-100 transition-colors ${focusRing}`}
          >
            <Square size={11} />
          </button>
          <button
            onClick={() => window.darkhub?.window?.close?.()}
            title={t('window.close', 'Fechar')}
            aria-label={t('window.close', 'Fechar')}
            className={`h-full px-4 flex items-center justify-center hover:bg-red-600 text-zinc-400 hover:text-white transition-colors ${focusRing}`}
          >
            <X size={13} />
          </button>
        </div>
      </div>

      <div className="flex flex-1 min-h-0 overflow-hidden">
        <aside className={`${collapsed ? 'w-16' : 'w-56'} bg-zinc-950 border-r border-zinc-800/80 flex min-h-0 flex-col overflow-hidden transition-[width] duration-150 shrink-0`}>
          <nav
            ref={navRef}
            aria-label={t('nav.main', 'Navegação principal')}
            onKeyDown={handleNavKeyDown}
            className="p-2 flex-1 min-h-0 overflow-y-auto overscroll-contain space-y-3"
          >
            {navSections.map((sec, idx) => (
              <div key={idx} className="space-y-0.5" role="group" aria-label={sec.category}>
                {!collapsed ? (
                  <p className="text-[10px] font-semibold text-zinc-500 uppercase tracking-wider px-2 py-0.5" aria-hidden="true">
                    {sec.category}
                  </p>
                ) : (
                  <div className="h-px bg-zinc-800 my-1 mx-2" aria-hidden="true" />
                )}
                <div className="space-y-0.5">
                  {sec.items.map((item) => {
                    const Icon = item.icon;
                    const isActive = currentPage === item.id;
                    const isPge = item.id === 'pge-portable';
                    return (
                      <button
                        key={item.id}
                        data-nav-item
                        onClick={() => handleMenuClick(item.id)}
                        disabled={isPge && pgeBusy}
                        title={collapsed ? item.label : undefined}
                        aria-label={collapsed ? item.label : undefined}
                        aria-current={isActive ? 'page' : undefined}
                        className={`w-full min-w-0 flex items-center ${collapsed ? 'justify-center' : 'justify-between'} px-2 py-1.5 rounded-md text-xs font-normal transition-colors duration-100 ${focusRing} ${
                          isActive
                            ? 'bg-zinc-850 text-white font-medium border border-zinc-700/60'
                            : 'text-zinc-400 hover:bg-zinc-900 hover:text-zinc-200 border border-transparent'
                        }`}
                      >
                        <div className="flex items-center space-x-2 min-w-0">
                          <Icon size={15} className={`shrink-0 ${isActive ? 'text-blue-400' : 'text-zinc-400'}`} />
                          {!collapsed && (
                            <span className="truncate text-[11.5px]">
                              {isPge && pgeBusy ? t('nav.pge.starting', 'Iniciando PGE...') : item.label}
                            </span>
                          )}
                        </div>
                        {!collapsed && item.badge && (
                          <span className="text-[9px] px-1 py-0.5 rounded bg-zinc-800 text-zinc-400 font-mono uppercase shrink-0">
                            {item.badge}
                          </span>
                        )}
                      </button>
                    );
                  })}
                </div>
              </div>
            ))}

            {!collapsed && pgeStatus ? (
              <div role="status" className={`mt-2 rounded border px-2.5 py-1.5 text-[11px] font-mono ${
                pgeStatus.ok
                  ? 'border-emerald-500/30 bg-emerald-500/10 text-emerald-300'
                  : 'border-red-500/30 bg-red-500/10 text-red-300'
              }`}>
                {pgeStatus.message}
              </div>
            ) : null}
          </nav>

          <div className="p-2 border-t border-zinc-800/80 shrink-0 bg-zinc-950/60 flex items-center gap-1">
            <button
              onClick={() => setCurrentPage('settings')}
              title={t('nav.settings', 'Configurações')}
              aria-current={currentPage === 'settings' ? 'page' : undefined}
              className={`flex-1 min-w-0 flex items-center ${collapsed ? 'justify-center' : 'space-x-2'} px-2 py-1.5 rounded-md border transition-colors duration-100 ${focusRing} ${
                currentPage === 'settings'
                  ? 'bg-zinc-850 text-white font-medium border-zinc-700/60'
                  : 'text-zinc-400 hover:bg-zinc-900 hover:text-zinc-200 border-transparent hover:border-zinc-800'
              }`}
            >
              <Settings size={15} className={`shrink-0 ${currentPage === 'settings' ? 'text-blue-400' : 'text-zinc-400'}`} />
              {!collapsed && <span className="truncate text-xs">{t('nav.settings', 'Configurações')}</span>}
            </button>
            <button
              onClick={() => setCollapsed(!collapsed)}
              className={`p-1.5 rounded-md text-zinc-400 hover:bg-zinc-900 hover:text-zinc-200 border border-transparent hover:border-zinc-800 transition-colors duration-100 shrink-0 ${focusRing}`}
              title={collapsed ? t('nav.expand', 'Expandir menu') : t('nav.collapse', 'Recolher menu')}
              aria-label={collapsed ? t('nav.expand', 'Expandir menu') : t('nav.collapse', 'Recolher menu')}
              aria-expanded={!collapsed}
            >
              {collapsed ? <ChevronRight size={15} /> : <ChevronLeft size={15} />}
            </button>
          </div>
        </aside>

        <main ref={mainRef} className="flex-1 min-w-0 overflow-y-auto bg-zinc-900/40 p-3 md:p-4 lg:p-5">
          {children}
        </main>
      </div>
      {showGuardian ? (
        <React.Suspense fallback={null}>
          <GuardianWidget />
        </React.Suspense>
      ) : null}
    </div>
  );
};

export default MainLayout;
