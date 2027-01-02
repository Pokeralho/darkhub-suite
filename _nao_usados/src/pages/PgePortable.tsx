import React, { useState, useEffect } from 'react';
import { 
  Gamepad2, Play, Terminal, FolderOpen, RefreshCw, CheckCircle2, 
  AlertTriangle, Loader2, Sparkles, Monitor, Maximize2, ExternalLink, ShieldCheck
} from 'lucide-react';
import { useI18n } from '../i18n/I18nProvider';

interface PgeStatus {
  ok?: boolean;
  userPgeDir?: string;
  isExtracted?: boolean;
  hasZip?: boolean;
  zipPath?: string | null;
  batExists?: boolean;
  batPath?: string | null;
  lseExists?: boolean;
  reswitchExists?: boolean;
  isLseRunning?: boolean;
  isReswitchRunning?: boolean;
  error?: string;
}

export default function PgePortable() {
  const { t } = useI18n();
  const [status, setStatus] = useState<PgeStatus | null>(null);
  const [loading, setLoading] = useState(true);
  const [actionBusy, setActionBusy] = useState<string | null>(null);
  const [feedback, setFeedback] = useState<{ ok: boolean; msg: string } | null>(null);

  const fetchStatus = async () => {
    try {
      if (window.darkhub?.pge?.getStatus) {
        const res = await window.darkhub.pge.getStatus();
        if (res?.ok) {
          setStatus(res);
        } else {
          setFeedback({ ok: false, msg: res?.error ?? 'Falha ao ler status do PGE Portable' });
        }
      }
    } catch (e: any) {
      setFeedback({ ok: false, msg: e?.message ?? 'Erro de comunicação com o sistema' });
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    fetchStatus();
    const interval = setInterval(fetchStatus, 3000);
    return () => clearInterval(interval);
  }, []);

  const handleLaunch = async (tool: 'lse' | 'reswitch' | 'bat' | 'folder') => {
    setActionBusy(tool);
    setFeedback({ ok: true, msg: 'Iniciando ' + (tool === 'lse' ? 'Lossless Scaling' : tool === 'reswitch' ? 'ReSwitch' : tool === 'bat' ? 'Launcher PGE' : 'Pasta') + '...' });
    try {
      if (window.darkhub?.pge?.launchTool) {
        const res = await window.darkhub.pge.launchTool(tool);
        if (res?.ok) {
          setFeedback({ 
            ok: true, 
            msg: tool === 'folder' 
              ? 'Pasta aberta no Windows Explorer!' 
              : `${res.app || 'Aplicativo'} iniciado com sucesso!` 
          });
          fetchStatus();
        } else {
          setFeedback({ ok: false, msg: res?.error ?? 'Falha ao iniciar ferramenta.' });
        }
      }
    } catch (e: any) {
      setFeedback({ ok: false, msg: e?.message ?? 'Erro ao executar ferramenta.' });
    } finally {
      setActionBusy(null);
      setTimeout(() => {
        setFeedback(prev => (prev?.ok ? null : prev));
      }, 5000);
    }
  };

  const handleExtract = async () => {
    setActionBusy('extract');
    setFeedback({ ok: true, msg: 'Extraindo arquivos do PGE Portable sob demanda...' });
    try {
      if (window.darkhub?.pge?.extract) {
        const res = await window.darkhub.pge.extract();
        if (res?.ok) {
          setFeedback({ ok: true, msg: 'Arquivos do PGE Portable sincronizados e prontos para uso!' });
          fetchStatus();
        } else {
          setFeedback({ ok: false, msg: res?.error ?? 'Falha na extração dos arquivos.' });
        }
      }
    } catch (e: any) {
      setFeedback({ ok: false, msg: e?.message ?? 'Erro durante a extração.' });
    } finally {
      setActionBusy(null);
    }
  };

  return (
    <div className="space-y-4 max-w-6xl mx-auto p-1 md:p-2 animate-fadeIn">
      {/* ── Header ────────────────────────────────────────────────────────── */}
      <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3 pb-3 border-b border-zinc-800/80">
        <div className="flex items-center gap-3">
          <div className="p-2.5 rounded-xl bg-purple-500/10 border border-purple-500/20 text-purple-400">
            <Gamepad2 size={24} />
          </div>
          <div>
            <div className="flex items-center gap-2">
              <h1 className="text-lg font-bold text-zinc-100 tracking-tight">PGE Portable</h1>
              <span className="text-[10px] px-2 py-0.5 rounded bg-purple-500/20 text-purple-300 font-mono border border-purple-500/30">
                Pokeralho Games Experience
              </span>
            </div>
            <p className="text-xs text-zinc-400">
              Lossless Scaling (LSE) & ReSwitch integrados para ultra-desempenho e escalonamento de jogos.
            </p>
          </div>
        </div>

        <div className="flex items-center gap-2">
          <button
            onClick={fetchStatus}
            disabled={loading}
            className="px-3 py-1.5 rounded-md bg-zinc-900 hover:bg-zinc-800 border border-zinc-800 text-zinc-300 text-xs flex items-center gap-1.5 transition-colors"
            title="Atualizar status dos processos"
          >
            <RefreshCw size={13} className={loading ? 'animate-spin' : ''} />
            <span>Atualizar</span>
          </button>
        </div>
      </div>

      {/* ── Visual Feedback Banner ────────────────────────────────────────── */}
      {feedback && (
        <div className={`p-3 rounded-lg border text-xs font-mono flex items-center justify-between animate-fadeIn ${
          feedback.ok 
            ? 'bg-emerald-500/10 border-emerald-500/30 text-emerald-300' 
            : 'bg-red-500/10 border-red-500/30 text-red-300'
        }`}>
          <div className="flex items-center gap-2">
            {feedback.ok ? <CheckCircle2 size={16} className="text-emerald-400 shrink-0" /> : <AlertTriangle size={16} className="text-red-400 shrink-0" />}
            <span>{feedback.msg}</span>
          </div>
          <button onClick={() => setFeedback(null)} className="text-zinc-500 hover:text-zinc-300 text-xs ml-3">✕</button>
        </div>
      )}

      {/* ── Main Utilities Cards ──────────────────────────────────────────── */}
      <div className="grid grid-cols-1 md:grid-cols-2 gap-3.5">
        {/* Card 1: Lossless Scaling */}
        <div className="p-4 rounded-xl border border-zinc-800 bg-zinc-900/90 hover:border-purple-500/40 transition-all space-y-3.5 shadow-sm flex flex-col justify-between">
          <div className="space-y-2">
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-2">
                <div className="p-2 rounded-lg bg-purple-500/10 text-purple-400">
                  <Maximize2 size={18} />
                </div>
                <div>
                  <h2 className="text-sm font-bold text-zinc-100">Lossless Scaling (LSE)</h2>
                  <span className="text-[10px] text-zinc-500 font-mono">LSEFree.exe</span>
                </div>
              </div>
              <span className={`text-[10px] px-2 py-0.5 rounded-full font-mono flex items-center gap-1 ${
                status?.isLseRunning 
                  ? 'bg-emerald-500/20 text-emerald-300 border border-emerald-500/30 animate-pulse' 
                  : 'bg-zinc-800 text-zinc-400'
              }`}>
                <span className={`w-1.5 h-1.5 rounded-full ${status?.isLseRunning ? 'bg-emerald-400' : 'bg-zinc-500'}`} />
                {status?.isLseRunning ? 'Em Execução' : 'Pronto'}
              </span>
            </div>
            <p className="text-xs text-zinc-400 leading-relaxed">
              Geração de quadros (Frame Generation) e upscaling universal para aumentar o FPS em qualquer jogo sem suporte nativo a DLSS/FSR.
            </p>
          </div>

          <div className="pt-2 border-t border-zinc-800/80 flex items-center justify-between gap-2">
            <span className="text-[11px] text-zinc-500 font-mono">
              Status: {status?.lseExists ? 'Instalado' : 'Requer Extração'}
            </span>
            <button
              onClick={() => handleLaunch('lse')}
              disabled={actionBusy === 'lse'}
              className="px-3.5 py-1.5 rounded-lg bg-purple-600 hover:bg-purple-500 text-white text-xs font-semibold flex items-center gap-1.5 transition-colors shadow-lg shadow-purple-600/20 disabled:opacity-50"
            >
              {actionBusy === 'lse' ? <Loader2 size={14} className="animate-spin" /> : <Play size={14} />}
              <span>Iniciar LSE</span>
            </button>
          </div>
        </div>

        {/* Card 2: ReSwitch */}
        <div className="p-4 rounded-xl border border-zinc-800 bg-zinc-900/90 hover:border-blue-500/40 transition-all space-y-3.5 shadow-sm flex flex-col justify-between">
          <div className="space-y-2">
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-2">
                <div className="p-2 rounded-lg bg-blue-500/10 text-blue-400">
                  <Monitor size={18} />
                </div>
                <div>
                  <h2 className="text-sm font-bold text-zinc-100">ReSwitch Display Tool</h2>
                  <span className="text-[10px] text-zinc-500 font-mono">ReSwitch.exe</span>
                </div>
              </div>
              <span className={`text-[10px] px-2 py-0.5 rounded-full font-mono flex items-center gap-1 ${
                status?.isReswitchRunning 
                  ? 'bg-emerald-500/20 text-emerald-300 border border-emerald-500/30 animate-pulse' 
                  : 'bg-zinc-800 text-zinc-400'
              }`}>
                <span className={`w-1.5 h-1.5 rounded-full ${status?.isReswitchRunning ? 'bg-emerald-400' : 'bg-zinc-500'}`} />
                {status?.isReswitchRunning ? 'Em Execução' : 'Pronto'}
              </span>
            </div>
            <p className="text-xs text-zinc-400 leading-relaxed">
              Utilitário de troca dinâmica e rápida de resolução de monitor, aspect ratio customizado e taxa de atualização em hertz (Hz).
            </p>
          </div>

          <div className="pt-2 border-t border-zinc-800/80 flex items-center justify-between gap-2">
            <span className="text-[11px] text-zinc-500 font-mono">
              Status: {status?.reswitchExists ? 'Instalado' : 'Requer Extração'}
            </span>
            <button
              onClick={() => handleLaunch('reswitch')}
              disabled={actionBusy === 'reswitch'}
              className="px-3.5 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 text-white text-xs font-semibold flex items-center gap-1.5 transition-colors shadow-lg shadow-blue-600/20 disabled:opacity-50"
            >
              {actionBusy === 'reswitch' ? <Loader2 size={14} className="animate-spin" /> : <Play size={14} />}
              <span>Iniciar ReSwitch</span>
            </button>
          </div>
        </div>

        {/* Card 3: Launcher Clássico (Prompt/CMD) */}
        <div className="p-4 rounded-xl border border-zinc-800 bg-zinc-900/90 hover:border-emerald-500/40 transition-all space-y-3.5 shadow-sm flex flex-col justify-between">
          <div className="space-y-2">
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-2">
                <div className="p-2 rounded-lg bg-emerald-500/10 text-emerald-400">
                  <Terminal size={18} />
                </div>
                <div>
                  <h2 className="text-sm font-bold text-zinc-100">Launcher Clássico PGE</h2>
                  <span className="text-[10px] text-zinc-500 font-mono">Pokeralho Games Launcher.bat</span>
                </div>
              </div>
              <span className="text-[10px] px-2 py-0.5 rounded bg-zinc-800 text-zinc-400 font-mono">
                Console CMD
              </span>
            </div>
            <p className="text-xs text-zinc-400 leading-relaxed">
              Abre o menu clássico de prompt de comando do Pokeralho Games com todas as opções originais e atalhos rápidos.
            </p>
          </div>

          <div className="pt-2 border-t border-zinc-800/80 flex items-center justify-between gap-2">
            <span className="text-[11px] text-zinc-500 font-mono">
              Status: {status?.batExists ? 'Pronto' : 'Requer Extração'}
            </span>
            <button
              onClick={() => handleLaunch('bat')}
              disabled={actionBusy === 'bat'}
              className="px-3.5 py-1.5 rounded-lg bg-zinc-800 hover:bg-zinc-700 text-zinc-100 text-xs font-semibold flex items-center gap-1.5 transition-colors border border-zinc-700 disabled:opacity-50"
            >
              {actionBusy === 'bat' ? <Loader2 size={14} className="animate-spin" /> : <Terminal size={14} />}
              <span>Abrir no CMD</span>
            </button>
          </div>
        </div>

        {/* Card 4: Explorar Diretório Local */}
        <div className="p-4 rounded-xl border border-zinc-800 bg-zinc-900/90 hover:border-amber-500/40 transition-all space-y-3.5 shadow-sm flex flex-col justify-between">
          <div className="space-y-2">
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-2">
                <div className="p-2 rounded-lg bg-amber-500/10 text-amber-400">
                  <FolderOpen size={18} />
                </div>
                <div>
                  <h2 className="text-sm font-bold text-zinc-100">Explorador de Arquivos</h2>
                  <span className="text-[10px] text-zinc-500 font-mono">Pasta do Usuário</span>
                </div>
              </div>
              <span className="text-[10px] px-2 py-0.5 rounded bg-zinc-800 text-zinc-400 font-mono">
                Explorer
              </span>
            </div>
            <p className="text-xs text-zinc-400 leading-relaxed">
              Abra o diretório local do PGE Portable no Windows Explorer para gerenciar arquivos de configuração e recursos adicionais.
            </p>
          </div>

          <div className="pt-2 border-t border-zinc-800/80 flex items-center justify-between gap-2">
            <span className="text-[11px] text-zinc-500 font-mono truncate max-w-[180px]" title={status?.userPgeDir}>
              {status?.userPgeDir || 'AppData'}
            </span>
            <button
              onClick={() => handleLaunch('folder')}
              disabled={actionBusy === 'folder'}
              className="px-3.5 py-1.5 rounded-lg bg-zinc-800 hover:bg-zinc-700 text-zinc-100 text-xs font-semibold flex items-center gap-1.5 transition-colors border border-zinc-700 disabled:opacity-50"
            >
              {actionBusy === 'folder' ? <Loader2 size={14} className="animate-spin" /> : <FolderOpen size={14} />}
              <span>Abrir Pasta</span>
            </button>
          </div>
        </div>
      </div>

      {/* ── Synchronization & Repair Diagnostic Box ──────────────────────── */}
      <div className="p-4 rounded-xl border border-zinc-800 bg-zinc-950/70 space-y-3">
        <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-2 pb-2.5 border-b border-zinc-800/60">
          <div className="flex items-center gap-2">
            <ShieldCheck size={16} className="text-purple-400" />
            <h3 className="text-xs font-semibold text-zinc-200 uppercase tracking-wider">
              Diagnóstico e Sincronização Sob Demanda
            </h3>
          </div>
          <div className="flex items-center gap-2">
            <button
              onClick={handleExtract}
              disabled={actionBusy === 'extract'}
              className="px-3 py-1 bg-zinc-800 hover:bg-zinc-750 text-zinc-200 text-xs font-medium rounded transition-colors border border-zinc-700/60 flex items-center gap-1.5"
            >
              {actionBusy === 'extract' ? <Loader2 size={13} className="animate-spin" /> : <RefreshCw size={13} />}
              <span>Re-extrair / Reparar Pacote</span>
            </button>
          </div>
        </div>

        <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5 text-xs font-mono">
          <div className="p-2.5 rounded bg-zinc-900 border border-zinc-850">
            <span className="text-zinc-500 block text-[10px]">DIRETÓRIO ATIVO:</span>
            <span className="text-zinc-300 truncate block mt-0.5" title={status?.userPgeDir}>
              {status?.userPgeDir || 'Localizável'}
            </span>
          </div>
          <div className="p-2.5 rounded bg-zinc-900 border border-zinc-850">
            <span className="text-zinc-500 block text-[10px]">PACOTE ZIP FONTE:</span>
            <span className="text-zinc-300 truncate block mt-0.5" title={status?.zipPath || 'PGEPortable.zip'}>
              {status?.hasZip ? 'Disponível em Recursos' : 'Não encontrado'}
            </span>
          </div>
          <div className="p-2.5 rounded bg-zinc-900 border border-zinc-850">
            <span className="text-zinc-500 block text-[10px]">INTEGRIDADE DOS EXECUTÁVEIS:</span>
            <span className={`block mt-0.5 ${status?.lseExists && status?.reswitchExists ? 'text-emerald-400' : 'text-amber-400'}`}>
              {status?.lseExists && status?.reswitchExists ? '✓ 100% Prontos' : '⚠️ Requer Sincronização'}
            </span>
          </div>
        </div>
      </div>
    </div>
  );
}
