import fs from 'node:fs';
import path from 'node:path';
import ElevationHelper from './ElevationHelper.js';
import DeepTweaksEngine from './DeepTweaksEngine.js';
import PowerEngine from './PowerEngine.js';
import StorageEngine from './StorageEngine.js';
import Logger from '../LoggerService.js';
import { runCommand, runPowerShell } from '../PowerShellRunner.js';
import {
  psQuote,
  parseDhSnapLines,
  bcdValueToArg,
  validatePagefileSizes,
  isValidFeatureName,
  isValidCapabilityName,
  isValidExecutionPolicy,
  isValidPciInstanceId,
  wrapMarkedScript,
  parseMarkedOutput
} from './OptimizerUtils.js';
import { partitionShared, claimShared, releaseShared, markApplied, clearApplied } from './sharedOwners.js';

const NOT_WINDOWS = { ok: false, error: 'Only Windows supported' };
const BCD_EXTRA = 'sys:bcd';
const LASTACCESS_EXTRA = 'sys:lastaccess';
const NETWORK_EXTRA = 'sys:networkExtreme';
const CPU_EXTRA = 'sys:cpuUnpark';
const PAGEFILE_EXTRA = 'sys:pagefile';
const CAPS_EXTRA = 'sys:capabilities';
const MSI_SET_ID = 'msi:display';
// DhCheck as the elevated runner defines it, for steps that ride inside another engine's batch
const DH_CHECK_FN = "function DhCheck([string]$what) { if ($LASTEXITCODE -ne 0) { throw ($what + ' falhou (codigo ' + $LASTEXITCODE + ')') } }";
const OP_TIMER = 'optimizer:timerTuning';
const OP_KERNEL = 'optimizer:kernelExtreme';
const OP_HARDCORE = 'optimizer:disableCoreIsolation';
const OP_NETWORK = 'optimizer:networkExtreme';
const OP_CPU = 'optimizer:cpuUnpark';
const HARDCORE_TWEAKS = ['tweak:disableVBS', 'tweak:disableHibernation'];
const KERNEL_TWEAKS = ['group:kernelCore', 'tweak:mmcssGames'];
const PIECE_LABEL = {
  [BCD_EXTRA]: 'dynamic tick (BCD)',
  [LASTACCESS_EXTRA]: 'último acesso do NTFS',
  'tweak:mmcssGames': 'perfil MMCSS de jogos',
  'tweak:disableHibernation': 'hibernação desativada'
};

export { wrapMarkedScript, parseMarkedOutput };

/** Core parking settings are hidden: `powercfg /query` prints nothing for them, /qh does. Last two values = AC, DC. */
const PS_READ_CPU_AC = `function DhAc([string]$scheme, [string]$alias) {
  $t = (& powercfg.exe /qh $scheme SUB_PROCESSOR $alias) | Out-String
  $m = [regex]::Matches($t, '0x[0-9a-fA-F]{8}')
  if ($m.Count -ge 2) { return [Convert]::ToInt32($m[$m.Count-2].Value.Substring(2), 16) }
  return '-'
}`;

/** Only SYSTEM can write the plans' registry keys, so values go back through powercfg and are read again. */
const PS_RESTORE_CPU_AC = `function DhDefault([string]$scheme, [string]$alias) {
  $ids = @{ CPMINCORES = '0cc5b647-c1df-4637-891a-dec35c318583'; CPMAXCORES = 'ea062031-0e34-4ff1-9b6d-eb1059334028' }
  $k = "HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Power\\PowerSettings\\54533251-82be-4824-96c1-47b60b740d00\\$($ids[$alias])\\DefaultPowerSchemeValues"
  foreach ($s in $scheme, '381b4222-f694-41f0-9685-ff5bb260df2e') {
    $v = (Get-ItemProperty -LiteralPath "$k\\$s" -Name AcSettingIndex -ErrorAction SilentlyContinue).AcSettingIndex
    if ($null -ne $v) { return [int]$v }
  }
  throw "sem valor padrao para $alias"
}
function DhSetAc([string]$scheme, [string]$alias, [int]$value) {
  & powercfg.exe /setacvalueindex $scheme SUB_PROCESSOR $alias $value | Out-Null
  DhCheck "powercfg $alias"
  if ([string](DhAc $scheme $alias) -ne [string]$value) { throw "o Windows nao manteve $alias" }
}`;

/** Saved values, one entry per power plan. */
const cpuSnapshots = (extra) => [extra, ...(Array.isArray(extra?.others) ? extra.others : [])]
  .filter((x) => /^[0-9a-fA-F-]{36}$/.test(String(x?.scheme || '')))
  .map(({ scheme, CPMINCORES, CPMAXCORES }) => ({ scheme, CPMINCORES, CPMAXCORES }));

class SystemEngine {
  /** Same protocol as ElevationHelper.runMarked (kept as a method so callers/tests can stub it per engine). */
  _runMarked(script, timeoutMs = 120000) {
    return ElevationHelper.runMarked(script, timeoutMs);
  }

  // ------------------------------------------------------------------ restore point
  /**
   * Creates a real restore point. Windows normally refuses a second one within 24h (and Checkpoint-Computer
   * only prints a warning); the throttle is lifted for this call only and the result is confirmed by the
   * sequence number of the newest restore point.
   */
  async createRestorePoint() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const script = `
$k = 'HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\SystemRestore'
$had = $null
$prop = Get-ItemProperty -Path $k -Name SystemRestorePointCreationFrequency -ErrorAction SilentlyContinue
if ($prop) { $had = $prop.SystemRestorePointCreationFrequency }
Enable-ComputerRestore -Drive ($env:SystemDrive + '\\') -ErrorAction SilentlyContinue
$before = Get-ComputerRestorePoint -ErrorAction SilentlyContinue | Sort-Object SequenceNumber | Select-Object -Last 1
$seqBefore = 0
if ($before) { $seqBefore = [int]$before.SequenceNumber }
try {
  Set-ItemProperty -Path $k -Name SystemRestorePointCreationFrequency -Value 0 -Type DWord -Force
  Checkpoint-Computer -Description 'DarkHub Optimizer Checkpoint' -RestorePointType MODIFY_SETTINGS -ErrorAction Stop
} finally {
  if ($null -eq $had) { Remove-ItemProperty -Path $k -Name SystemRestorePointCreationFrequency -ErrorAction SilentlyContinue }
  else { Set-ItemProperty -Path $k -Name SystemRestorePointCreationFrequency -Value $had -Type DWord -Force -ErrorAction SilentlyContinue }
}
$after = Get-ComputerRestorePoint -ErrorAction SilentlyContinue | Sort-Object SequenceNumber | Select-Object -Last 1
if (-not $after -or [int]$after.SequenceNumber -le $seqBefore) { throw 'O Windows nao criou o ponto de restauracao (Protecao do Sistema desativada ou bloqueada por politica).' }
Write-Output ('DHRP|' + $after.SequenceNumber)`;
    const r = await this._runMarked(script, 180000);
    if (!r.ok) return { ok: false, error: `Não foi possível criar o ponto de restauração: ${r.error}` };
    const seq = /^DHRP\|(\d+)/m.exec(r.out)?.[1];
    return { ok: true, verified: true, msg: `Ponto de restauração criado e confirmado (nº ${seq ?? '?'}): "DarkHub Optimizer Checkpoint".` };
  }

  // ------------------------------------------------------------------ cleaning
  /**
   * Honest scope: clears the user's "recent" history lists (Run box, typed paths, recent documents), the icon cache
   * file and the temp folders (measured). It does NOT "clean the registry" of orphan keys - that is not safe nor useful.
   */
  async cleanRegistryAndTemp() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const script = `
$ErrorActionPreference = 'SilentlyContinue'
$base = 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer'
$cleared = 0
$keys = @()
foreach ($sub in 'RunMRU','TypedPaths') { $k = Get-Item -LiteralPath ($base + '\\' + $sub); if ($k) { $keys += $k } }
$rd = Get-Item -LiteralPath ($base + '\\RecentDocs')
if ($rd) { $keys += $rd; $keys += @(Get-ChildItem -LiteralPath $rd.PSPath -Recurse) }
foreach ($k in $keys) {
  foreach ($n in $k.GetValueNames()) {
    if ($n -ne '') { Remove-ItemProperty -LiteralPath $k.PSPath -Name $n -Force; if ($?) { $cleared++ } }
  }
}
Write-Output ('DHMRU|' + $cleared)
$ic = Join-Path $env:LOCALAPPDATA 'IconCache.db'
if (Test-Path -LiteralPath $ic) {
  Remove-Item -LiteralPath $ic -Force
  if (Test-Path -LiteralPath $ic) { Write-Output 'DHICON|locked' } else { Write-Output 'DHICON|removed' }
} else { Write-Output 'DHICON|absent' }`;
    let history = 'não foi possível limpar o histórico';
    let psOk = false;
    try {
      const r = await runPowerShell(script, { timeoutMs: 30000, trim: true });
      const mru = /^DHMRU\|(\d+)/m.exec(r.stdout || '');
      const icon = /^DHICON\|(\w+)/m.exec(r.stdout || '')?.[1];
      if (mru) {
        psOk = true;
        const iconTxt = icon === 'removed' ? 'cache de ícones removido (será recriado)' : icon === 'locked' ? 'cache de ícones em uso (mantido)' : 'sem arquivo de cache de ícones';
        history = `${mru[1]} entrada(s) de histórico (Executar/caminhos digitados/documentos recentes) apagada(s); ${iconTxt}`;
      }
    } catch (e) {
      history = `histórico não limpo: ${e?.message ?? e}`;
    }
    const temp = await StorageEngine.cleanTempFiles();
    const ok = psOk || temp.ok;
    return {
      ok,
      ...(ok ? {} : { error: 'Nada pôde ser limpo.' }),
      freedBytes: temp.freedBytes || 0,
      msg: `${history}. Arquivos temporários: ${temp.msg}`
    };
  }

  /**
   * Opens a visible elevated console running DISM (component store repair) and then SFC. The app cannot observe
   * the end of the repair, so the message says so.
   */
  async repairWindows() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const cmd = '/k echo Reparando arquivos do Windows - DISM e depois SFC. Nao feche esta janela. && DISM /Online /Cleanup-Image /RestoreHealth && sfc /scannow && echo. && echo Reparo concluido. Leia o resultado acima. && pause';
    const script = `
$p = Start-Process -FilePath 'cmd.exe' -ArgumentList ${psQuote(cmd)} -PassThru
if (-not $p) { throw 'nao foi possivel abrir o console de reparo' }
Write-Output ('DHPID|' + $p.Id)`;
    const r = await this._runMarked(script, 60000);
    if (!r.ok) return { ok: false, error: `Reparo não iniciado: ${r.error}` };
    return { ok: true, started: true, msg: 'Janela de reparo (DISM + SFC) aberta como administrador. Pode levar de 10 a 30 minutos; o resultado aparece nessa janela (o app não acompanha o término).' };
  }

  /**
   * The previous implementation downloaded and ran a third-party activation script from the internet with admin rights.
   * That is not an "optimization", it is remote code execution (and a licensing violation). It now just opens the
   * official Windows activation page.
   */
  // DarkOS: no remote scripts and no activation bypass. Opens the official Windows activation settings page
  // (ms-settings:activation), where the user can enter a genuine product key or sign in with a digital license.
  async activateWindows() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    try {
      await runPowerShell(`Start-Process 'ms-settings:activation'`);
      return { ok: true, msg: 'Página oficial de Ativação do Windows aberta (Configurações > Sistema > Ativação). Use uma chave de produto genuína ou sua licença digital.' };
    } catch (err) {
      return { ok: false, error: err?.message ?? String(err) };
    }
  }

  // ------------------------------------------------------------------ power
  async setPerformanceMode(mode) {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    return mode === 'ultimate' ? PowerEngine.setUltimate() : PowerEngine.setHighPerformance();
  }

  // ------------------------------------------------------------------ boot configuration + NTFS (shared, snapshot based)
  _lowLevelReadBlock({ timer, lastAccess }) {
    const lines = [];
    if (timer) {
      lines.push(`$bcdTxt = (& bcdedit.exe /enum '{current}') | Out-String
DhCheck 'bcdedit /enum'
foreach ($n in 'disabledynamictick','useplatformtick','useplatformclock') {
  $m = [regex]::Match($bcdTxt, '(?im)^\\s*' + $n + '\\s+(\\S+)')
  if ($m.Success) { Write-Output ('@TAG@|' + $n + '|' + $m.Groups[1].Value) } else { Write-Output ('@TAG@|' + $n + '|-') }
}`);
    }
    if (lastAccess) {
      lines.push(`$laTxt = (& fsutil.exe behavior query disablelastaccess) | Out-String
$laM = [regex]::Match($laTxt, '=\\s*(\\d+)')
if ($laM.Success) { Write-Output ('@TAG@|lastaccess|' + $laM.Groups[1].Value) } else { Write-Output '@TAG@|lastaccess|-' }`);
    }
    return lines.join('\r\n');
  }

  async _applyLowLevel({ timer = false, lastAccess = false }) {
    const parts = [this._lowLevelReadBlock({ timer, lastAccess }).replace(/@TAG@/g, 'DHSNAP')];
    if (timer) parts.push("& bcdedit.exe /set disabledynamictick yes | Out-Null\r\nDhCheck 'bcdedit /set disabledynamictick'");
    if (lastAccess) parts.push("& fsutil.exe behavior set disablelastaccess 1 | Out-Null\r\nDhCheck 'fsutil behavior set disablelastaccess'");
    parts.push(this._lowLevelReadBlock({ timer, lastAccess }).replace(/@TAG@/g, 'DHAFT'));
    const r = await this._runMarked(parts.join('\r\n'), 90000);
    const before = parseDhSnapLines(r.out, 'DHSNAP');
    const after = parseDhSnapLines(r.out, 'DHAFT');

    // keep the ORIGINAL values: never overwrite a snapshot while our change is still in place
    if (timer && before.disabledynamictick !== undefined && (!DeepTweaksEngine.getExtra(BCD_EXTRA) || bcdValueToArg(before.disabledynamictick) !== 'yes')) {
      DeepTweaksEngine.saveExtra(BCD_EXTRA, { disabledynamictick: before.disabledynamictick, useplatformtick: before.useplatformtick, useplatformclock: before.useplatformclock });
    }
    if (lastAccess && before.lastaccess !== undefined && (!DeepTweaksEngine.getExtra(LASTACCESS_EXTRA) || before.lastaccess !== '1')) {
      const n = Number.parseInt(before.lastaccess, 10);
      if (Number.isInteger(n)) DeepTweaksEngine.saveExtra(LASTACCESS_EXTRA, { value: n });
    }

    const problems = [];
    if (!r.ok) problems.push(r.error);
    if (r.ok && timer && bcdValueToArg(after.disabledynamictick) !== 'yes') problems.push('bcdedit não confirmou disabledynamictick=Yes (Secure Boot/política pode bloquear)');
    if (r.ok && lastAccess && after.lastaccess !== '1') problems.push('fsutil não confirmou disablelastaccess=1');
    return { ok: problems.length === 0, error: problems.join('; '), before, after };
  }

  async _revertLowLevel({ timer = false, lastAccess = false }) {
    const plan = this._revertLowLevelPlan({ timer, lastAccess });
    const r = await this._runMarked(plan.script, 90000);
    if (!r.ok) return { ok: false, error: r.error };
    return plan.finish(r.out);
  }

  /** The restore script for the BCD / NTFS pieces and the check of its DHAFT read-back (snapshots cleared on success). */
  _revertLowLevelPlan({ timer = false, lastAccess = false }) {
    const lines = [];
    const snapBcd = timer ? DeepTweaksEngine.getExtra(BCD_EXTRA) : null;
    const snapLa = lastAccess ? DeepTweaksEngine.getExtra(LASTACCESS_EXTRA) : null;
    if (timer) {
      for (const name of ['disabledynamictick', 'useplatformtick', 'useplatformclock']) {
        if (!snapBcd && name !== 'disabledynamictick') continue; // never touch values we did not change
        const arg = snapBcd ? bcdValueToArg(snapBcd[name]) : null;
        lines.push(arg
          ? `& bcdedit.exe /set ${name} ${arg} | Out-Null\r\nDhCheck 'bcdedit /set ${name}'`
          : `& bcdedit.exe /deletevalue ${name} | Out-Null`); // "element not found" is fine here
      }
    }
    if (lastAccess) {
      const v = Number.isInteger(snapLa?.value) && snapLa.value >= 0 && snapLa.value <= 3 ? snapLa.value : 2;
      lines.push(`& fsutil.exe behavior set disablelastaccess ${v} | Out-Null\r\nDhCheck 'fsutil behavior set disablelastaccess'`);
    }
    lines.push(this._lowLevelReadBlock({ timer, lastAccess }).replace(/@TAG@/g, 'DHAFT'));
    const finish = (out) => {
    const after = parseDhSnapLines(out, 'DHAFT');
    const bad = [];
    if (timer) {
      const want = snapBcd ? bcdValueToArg(snapBcd.disabledynamictick) : null;
      const got = bcdValueToArg(after.disabledynamictick);
      if (want !== got) bad.push('disabledynamictick');
    }
    if (lastAccess) {
      const want = Number.isInteger(snapLa?.value) && snapLa.value >= 0 && snapLa.value <= 3 ? snapLa.value : 2;
      if (after.lastaccess !== undefined && after.lastaccess !== '-' && Number.parseInt(after.lastaccess, 10) !== want) bad.push('disablelastaccess');
    }
    if (bad.length) return { ok: false, error: `Não foi possível restaurar: ${bad.join(', ')}` };
    if (timer) DeepTweaksEngine.clearExtra(BCD_EXTRA);
    if (lastAccess) DeepTweaksEngine.clearExtra(LASTACCESS_EXTRA);
    return { ok: true };
    };
    return { script: lines.join('\r\n'), finish };
  }

  _pieces({ tweaks = [], timer = false, lastAccess = false }) {
    return [...tweaks, ...(timer ? [BCD_EXTRA] : []), ...(lastAccess ? [LASTACCESS_EXTRA] : [])];
  }

  /** After a VERIFIED apply: claim the shared pieces and record the ":applied" marker the status reads. */
  _markComposite(opId, spec) {
    claimShared(DeepTweaksEngine, opId, this._pieces(spec));
    markApplied(DeepTweaksEngine, opId);
  }

  /**
   * Reverts only the pieces no other still-applied operation claims (Hardcore and Kernel share the NTFS last-access
   * value; Kernel and Timer share the BCD dynamic tick; Kernel and the MMCSS operation share tweak:mmcssGames...).
   * On success releases this operation's claims and clears its ":applied" marker.
   */
  async _revertComposite(opId, { tweaks = [], timer = false, lastAccess = false }) {
    const pieces = this._pieces({ tweaks, timer, lastAccess });
    const { free, kept } = partitionShared(DeepTweaksEngine, opId, pieces);
    const problems = [];
    const freeTweaks = tweaks.filter((t) => free.includes(t));
    const t = timer && free.includes(BCD_EXTRA);
    const la = lastAccess && free.includes(LASTACCESS_EXTRA);
    if (freeTweaks.length && (t || la)) {
      // registry, BCD and NTFS restored in ONE elevated run: a single UAC prompt when the app is not elevated
      const plan = this._revertLowLevelPlan({ timer: t, lastAccess: la });
      const reg = await DeepTweaksEngine.revertTweaks(freeTweaks, undefined, { exact: true, extraCommand: `${DH_CHECK_FN}\r\n${plan.script}` });
      if (!reg.ok) problems.push(reg.error);
      const low = plan.finish(reg.stdout || '');
      if (!low.ok) problems.push(low.error);
    } else if (freeTweaks.length) {
      const reg = await DeepTweaksEngine.revertTweaks(freeTweaks, undefined, { exact: true });
      if (!reg.ok) problems.push(reg.error);
    } else if (t || la) {
      const low = await this._revertLowLevel({ timer: t, lastAccess: la });
      if (!low.ok) problems.push(low.error);
    }
    if (problems.length) return { ok: false, error: problems.join(' | ') };
    releaseShared(DeepTweaksEngine, opId, pieces);
    clearApplied(DeepTweaksEngine, opId);
    const keptNote = kept.length ? ` Mantido(s) porque outra otimização aplicada ainda usa: ${kept.map((p) => PIECE_LABEL[p] || p).join(', ')}.` : '';
    return { ok: true, keptNote, kept };
  }

  /**
   * Timer tuning: bcdedit /set disabledynamictick yes. Needs a reboot, and the benefit (steadier timer ticks)
   * is small and hardware dependent; it can raise idle power use. The previous value is snapshotted.
   */
  async applyTimerTuning() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const r = await this._applyLowLevel({ timer: true });
    if (!r.ok) return { ok: false, error: `Falha ao ajustar o timer: ${r.error}` };
    this._markComposite(OP_TIMER, { timer: true });
    return { ok: true, verified: true, requiresReboot: true, msg: 'disabledynamictick=Yes gravado e verificado no BCD. REINICIE o Windows para valer. Ganho pequeno e dependente do hardware; pode aumentar o consumo em repouso. Isto NÃO altera a resolução do timer por si só.' };
  }

  async revertTimerTuning() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const r = await this._revertComposite(OP_TIMER, { timer: true });
    if (!r.ok) return { ok: false, error: r.error };
    return { ok: true, requiresReboot: true, msg: `Configuração de timer do BCD restaurada. Reinicie o Windows.${r.keptNote}` };
  }

  // ------------------------------------------------------------------ hardcore (VBS off) / kernel
  async applyHardcoreGamerMode() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const reg = await DeepTweaksEngine.applyTweaks(HARDCORE_TWEAKS);
    const low = await this._applyLowLevel({ lastAccess: true });
    const problems = [];
    if (!reg.ok) problems.push(reg.error);
    if (!low.ok) problems.push(low.error);
    if (problems.length) return { ok: false, error: problems.join(' | '), requiresReboot: true };
    this._markComposite(OP_HARDCORE, { tweaks: HARDCORE_TWEAKS, lastAccess: true });
    return {
      ok: true,
      verified: true,
      requiresReboot: true,
      msg: 'Modo Hardcore aplicado e verificado: VBS/Integridade de Memória desligados, hibernação desativada e atualização de "último acesso" do NTFS desligada. ALERTA: a proteção contra malware de kernel foi reduzida. REINICIE o Windows. Use "Reverter" para voltar exatamente ao estado anterior.'
    };
  }

  async revertHardcoreGamerMode() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const r = await this._revertComposite(OP_HARDCORE, { tweaks: HARDCORE_TWEAKS, lastAccess: true });
    if (!r.ok) return { ok: false, error: r.error };
    return { ok: true, requiresReboot: true, msg: `Modo Hardcore revertido aos valores salvos antes da aplicação. Reinicie o computador.${r.keptNote}` };
  }

  /**
   * Kernel/latency mod. What is real here: Win32PrioritySeparation=0x26 (foreground boost), DisablePagingExecutive,
   * the MMCSS "Games" profile, NTFS last-access updates off and dynamic tick off. Dropped because they were wrong
   * or harmful: fsutil memoryusage 2 (default is 1; 0 is invalid), 8.3 names off (breaks legacy installers) and
   * LargeSystemCache (already 0 on clients). HAGS is no longer touched/deleted here.
   */
  async applyExtremeKernelMod() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const reg = await DeepTweaksEngine.applyTweaks(KERNEL_TWEAKS);
    const low = await this._applyLowLevel({ timer: true, lastAccess: true });
    const problems = [];
    if (!reg.ok) problems.push(reg.error);
    if (!low.ok) problems.push(low.error);
    if (problems.length) return { ok: false, error: problems.join(' | '), requiresReboot: true };
    this._markComposite(OP_KERNEL, { tweaks: KERNEL_TWEAKS, timer: true, lastAccess: true });
    return {
      ok: true,
      verified: true,
      requiresReboot: true,
      msg: 'Aplicado e verificado: prioridade de primeiro plano (0x26), DisablePagingExecutive, perfil MMCSS de jogos, último acesso do NTFS desligado e dynamic tick desligado. REINICIE o Windows. Ganhos reais porém pequenos; DisablePagingExecutive mantém código do kernel na RAM (use só com 16 GB ou mais).'
    };
  }

  async revertExtremeKernelMod() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const r = await this._revertComposite(OP_KERNEL, { tweaks: KERNEL_TWEAKS, timer: true, lastAccess: true });
    if (!r.ok) return { ok: false, error: r.error };
    return { ok: true, requiresReboot: true, msg: `Kernel, agendador multimídia, NTFS e timer restaurados aos valores anteriores (snapshot). Reinicie o Windows.${r.keptNote}` };
  }

  // ------------------------------------------------------------------ network (extreme)
  /**
   * What is real: Receive Segment Coalescing off (lower per-packet latency, more CPU) and RSS on. Removed: InitialRto=2000
   * (higher than the 1000 ms default: slower retransmits), DefaultTTL, EnableTCPA/EnableRSS (obsolete values) and
   * timestamps/autotuning on the "InternetCustom" template: Windows gives connections the "Internet" one, so they
   * changed nothing.
   */
  async applyExtremeNetworkMod() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const readBlock = (tag) => `$o = Get-NetOffloadGlobalSetting -ErrorAction Stop
Write-Output ('${tag}|rsc|' + $o.ReceiveSegmentCoalescing)
Write-Output ('${tag}|rss|' + $o.ReceiveSideScaling)`;
    const script = `${readBlock('DHSNAP')}
Set-NetOffloadGlobalSetting -ReceiveSegmentCoalescing Disabled -ReceiveSideScaling Enabled -ErrorAction Stop
${readBlock('DHAFT')}`;
    const r = await this._runMarked(script, 90000);
    const before = parseDhSnapLines(r.out, 'DHSNAP');
    const after = parseDhSnapLines(r.out, 'DHAFT');
    const saved = DeepTweaksEngine.getExtra(NETWORK_EXTRA);
    if (before.rsc && (!saved || /^enabled$/i.test(before.rsc))) DeepTweaksEngine.saveExtra(NETWORK_EXTRA, { ...saved, ...before });
    if (!r.ok) return { ok: false, error: `Falha ao ajustar a pilha TCP: ${r.error}` };
    const bad = [];
    if (!/^disabled$/i.test(after.rsc || '')) bad.push('RSC');
    if (!/^enabled$/i.test(after.rss || '')) bad.push('RSS');
    if (bad.length) return { ok: false, error: `O Windows não confirmou: ${bad.join(', ')}` };
    markApplied(DeepTweaksEngine, OP_NETWORK);
    return { ok: true, verified: true, msg: 'Pilha TCP ajustada e verificada: RSC desligado (menos latência por pacote, um pouco mais de CPU) e RSS ligado. NÃO aumenta a velocidade da internet; o efeito em ping é pequeno.' };
  }

  /** Applied by DarkHub and still in force (a driver or another tool can turn RSC back on). */
  async networkExtremeStatus() {
    if (!DeepTweaksEngine.getExtra(`sys:applied:${OP_NETWORK}`)) return false;
    try {
      const r = await runPowerShell('[string](Get-NetOffloadGlobalSetting -ErrorAction Stop).ReceiveSegmentCoalescing', { timeoutMs: 20000, trim: true });
      if (r.code === 0 && r.stdout) return /^disabled$/i.test(String(r.stdout).trim());
    } catch { /* unreadable: keep what the marker says */ }
    return true;
  }

  async revertExtremeNetworkMod() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const snap = DeepTweaksEngine.getExtra(NETWORK_EXTRA);
    const word = /^[A-Za-z]{3,30}$/;
    const v = (k, d) => (word.test(String(snap?.[k] || '')) ? snap[k] : d);
    // versions up to 0.9.7 also changed this template
    const legacyTemplate = snap?.timestamps ? `Set-NetTCPSetting -SettingName InternetCustom -Timestamps ${v('timestamps', 'Disabled')} -AutoTuningLevelLocal ${v('autotuning', 'Normal')} -ErrorAction Stop\n` : '';
    const script = `Set-NetOffloadGlobalSetting -ReceiveSegmentCoalescing ${v('rsc', 'Enabled')} -ReceiveSideScaling ${v('rss', 'Enabled')} -ErrorAction Stop
${legacyTemplate}$o = Get-NetOffloadGlobalSetting
Write-Output ('DHAFT|rsc|' + $o.ReceiveSegmentCoalescing)`;
    const r = await this._runMarked(script, 60000);
    if (!r.ok) return { ok: false, error: `Falha ao restaurar a pilha TCP: ${r.error}` };
    const after = parseDhSnapLines(r.out, 'DHAFT');
    if (after.rsc && after.rsc.toLowerCase() !== v('rsc', 'Enabled').toLowerCase()) return { ok: false, error: 'O Windows não confirmou a restauração do RSC.' };
    DeepTweaksEngine.clearExtra(NETWORK_EXTRA);
    clearApplied(DeepTweaksEngine, OP_NETWORK);
    return { ok: true, msg: snap ? 'Pilha TCP restaurada exatamente como estava.' : 'Pilha TCP restaurada aos padrões do Windows (sem snapshot anterior).' };
  }

  // ------------------------------------------------------------------ CPU core parking
  async applyCpuUnpark() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const script = `${PS_READ_CPU_AC}
$act = (& powercfg.exe /getactivescheme) | Out-String
$g = [regex]::Match($act, '[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}')
if (-not $g.Success) { throw 'nao foi possivel identificar o plano de energia ativo' }
$scheme = $g.Value
Write-Output ('DHSNAP|scheme|' + $scheme)
foreach ($a in 'CPMINCORES','CPMAXCORES') { Write-Output ('DHSNAP|' + $a + '|' + (DhAc $scheme $a)) }
& powercfg.exe /setacvalueindex $scheme SUB_PROCESSOR CPMINCORES 100 | Out-Null
DhCheck 'powercfg CPMINCORES'
& powercfg.exe /setacvalueindex $scheme SUB_PROCESSOR CPMAXCORES 100 | Out-Null
& powercfg.exe /setactive $scheme | Out-Null
DhCheck 'powercfg /setactive'
foreach ($a in 'CPMINCORES','CPMAXCORES') { Write-Output ('DHAFT|' + $a + '|' + (DhAc $scheme $a)) }`;
    const r = await this._runMarked(script, 60000);
    const before = parseDhSnapLines(r.out, 'DHSNAP');
    const after = parseDhSnapLines(r.out, 'DHAFT');
    if (before.scheme) {
      // one snapshot per plan: applying again after switching plans must not lose the first plan's values
      const saved = cpuSnapshots(DeepTweaksEngine.getExtra(CPU_EXTRA));
      const known = saved.some((x) => x.scheme === before.scheme);
      if (!known || before.CPMINCORES !== '100') {
        DeepTweaksEngine.saveExtra(CPU_EXTRA, { ...before, others: saved.filter((x) => x.scheme !== before.scheme) });
      }
    }
    if (!r.ok) return { ok: false, error: `Falha ao ajustar o estacionamento de núcleos: ${r.error}` };
    if (after.CPMINCORES !== '100') return { ok: false, error: 'O Windows não confirmou o valor (CPMINCORES) no plano ativo.' };
    markApplied(DeepTweaksEngine, OP_CPU);
    return { ok: true, verified: true, msg: 'Núcleos mantidos ativos (mínimo 100%) no plano de energia ativo, quando ligado na tomada. Só vale para o plano atual; aumenta consumo e calor. Em CPUs híbridas/Windows 11 o ganho costuma ser mínimo.' };
  }

  /** Applied by DarkHub and still true for the plan that is active NOW (each plan has its own value). */
  async cpuUnparkStatus(activeScheme) {
    if (!DeepTweaksEngine.getExtra(`sys:applied:${OP_CPU}`)) return false;
    if (!activeScheme) return true;
    try {
      const r = await runCommand('powercfg.exe', ['/qh', activeScheme, 'SUB_PROCESSOR', 'CPMINCORES'], { timeoutMs: 15000 });
      const values = String(r.stdout || '').match(/0x[0-9a-f]{8}/gi) || [];
      if (values.length >= 2) return Number.parseInt(values[values.length - 2], 16) === 100; // last two = AC, DC
    } catch { /* unreadable: keep what the marker says */ }
    return true;
  }

  async revertCpuUnpark() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const snaps = cpuSnapshots(DeepTweaksEngine.getExtra(CPU_EXTRA));
    if (!snaps.length) {
      return { ok: false, error: 'Não há valores salvos para restaurar o estacionamento de núcleos. Use "Equilibrado" no plano de energia para voltar ao padrão.' };
    }
    const lines = [];
    for (const snap of snaps) {
      const sets = [];
      for (const a of ['CPMINCORES', 'CPMAXCORES']) {
        const val = Number.parseInt(snap[a], 10);
        if (Number.isInteger(val) && val >= 0 && val <= 100) sets.push(`DhSetAc '${snap.scheme}' '${a}' ${val}`);
        // '-' = versions up to 0.9.7 could not read the hidden setting: go back to the Windows default for the plan
        else if (snap[a] === '-') sets.push(`DhSetAc '${snap.scheme}' '${a}' (DhDefault '${snap.scheme}' '${a}')`);
      }
      if (!sets.length) continue;
      // a plan deleted since then has nothing to restore. Re-activate only the plan that is active now (that reloads
      // its values): /setactive on another one would silently switch the user's plan.
      lines.push(`if ($dhPlans -match '${snap.scheme}') {
${sets.join('\r\n')}
if ($dhAct -match '${snap.scheme}') {
  & powercfg.exe /setactive ${snap.scheme} | Out-Null
  DhCheck 'powercfg /setactive'
}
}`);
    }
    if (!lines.length) return { ok: false, error: 'Snapshot sem valores utilizáveis.' };
    const r = await this._runMarked(`${PS_READ_CPU_AC}
${PS_RESTORE_CPU_AC}
$dhPlans = (& powercfg.exe /list) | Out-String
$dhAct = (& powercfg.exe /getactivescheme) | Out-String
${lines.join('\r\n')}
$global:LASTEXITCODE = 0`, 60000);
    if (!r.ok) return { ok: false, error: `Falha ao restaurar: ${r.error}` };
    DeepTweaksEngine.clearExtra(CPU_EXTRA);
    clearApplied(DeepTweaksEngine, OP_CPU);
    return { ok: true, msg: 'Estacionamento de núcleos restaurado aos valores anteriores do plano.' };
  }

  // ------------------------------------------------------------------ MSI mode (GPU only)
  async _displayPciIds() {
    try {
      const r = await runPowerShell("Get-PnpDevice -Class Display -PresentOnly -ErrorAction Stop | Where-Object { $_.InstanceId -like 'PCI\\*' } | ForEach-Object { $_.InstanceId }", { timeoutMs: 20000, trim: true });
      if (r.code !== 0) return [];
      return String(r.stdout || '').split(/\r?\n/).map((s) => s.trim()).filter(isValidPciInstanceId);
    } catch {
      return [];
    }
  }

  _msiKey(id) {
    return `HKLM\\SYSTEM\\CurrentControlSet\\Enum\\${id}\\Device Parameters\\Interrupt Management\\MessageSignaledInterruptProperties`;
  }

  /**
   * MSI (message signaled interrupts) for GRAPHICS adapters only. The previous version forced MessageNumberLimit=2048
   * and a priority policy on every PCI device (storage/USB/network controllers included), which can make a PC unbootable.
   */
  async applyMsiMode() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const ids = await this._displayPciIds();
    if (!ids.length) return { ok: false, error: 'Nenhuma placa de vídeo PCI encontrada (GPUs virtuais/básicas são ignoradas).' };
    const res = await DeepTweaksEngine.applyChangeSet({
      id: MSI_SET_ID,
      title: 'Modo MSI para a GPU',
      changes: ids.map((id) => ({ key: this._msiKey(id), name: 'MSISupported', type: 'REG_DWORD', data: '1' })),
      requiresReboot: true
    });
    if (!res.ok) return { ok: false, error: res.error };
    return { ok: true, verified: true, requiresReboot: true, msg: `MSISupported=1 gravado e verificado em ${ids.length} placa(s) de vídeo. REINICIE o Windows. Muitas GPUs modernas já usam MSI; o ganho é pequeno e só em latência de interrupção. Se houver instabilidade, use "Reverter".` };
  }

  async revertMsiMode() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const ids = await this._displayPciIds();
    const res = await DeepTweaksEngine.restoreChangeSet({
      id: MSI_SET_ID,
      title: 'Modo MSI para a GPU',
      fallbackChanges: ids.map((id) => ({ key: this._msiKey(id), name: 'MSISupported', deleteValue: true })),
      requiresReboot: true
    });
    if (!res.ok) return { ok: false, error: res.error };
    return { ok: true, requiresReboot: true, msg: 'Modo MSI da GPU restaurado ao valor anterior. Reinicie o Windows.' };
  }

  // ------------------------------------------------------------------ pagefile / hibernation / policies / features
  /** setPagefile('auto') = let Windows manage it. Otherwise custom sizes in MB on the system drive. */
  async setPagefile(initialMb, maxMb) {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const auto = String(initialMb).toLowerCase() === 'auto' || Number(initialMb) === 0;
    let sizes = null;
    if (!auto) {
      sizes = validatePagefileSizes(initialMb, maxMb);
      if (!sizes.ok) return { ok: false, error: sizes.error };
    }
    const snapshotBlock = `$cs = Get-CimInstance Win32_ComputerSystem
Write-Output ('DHSNAP|auto|' + $cs.AutomaticManagedPagefile)
$pfs = @(Get-CimInstance Win32_PageFileSetting -ErrorAction SilentlyContinue)
Write-Output ('DHSNAP|pf|' + (($pfs | ForEach-Object { $_.Name + ',' + $_.InitialSize + ',' + $_.MaximumSize }) -join ';'))`;
    const applyBlock = auto
      ? `Set-CimInstance -InputObject $cs -Property @{ AutomaticManagedPagefile = $true }
$cs2 = Get-CimInstance Win32_ComputerSystem
if (-not $cs2.AutomaticManagedPagefile) { throw 'o Windows nao confirmou o gerenciamento automatico' }`
      : `Set-CimInstance -InputObject $cs -Property @{ AutomaticManagedPagefile = $false }
$name = ($env:SystemDrive + '\\pagefile.sys')
$pf = Get-CimInstance Win32_PageFileSetting | Where-Object { $_.Name -ieq $name }
if ($pf) { Set-CimInstance -InputObject $pf -Property @{ InitialSize = [uint32]${sizes.init}; MaximumSize = [uint32]${sizes.max} } }
else { New-CimInstance -ClassName Win32_PageFileSetting -Property @{ Name = $name; InitialSize = [uint32]${sizes.init}; MaximumSize = [uint32]${sizes.max} } | Out-Null }
$v = Get-CimInstance Win32_PageFileSetting | Where-Object { $_.Name -ieq $name }
if (-not $v -or [int]$v.InitialSize -ne ${sizes.init} -or [int]$v.MaximumSize -ne ${sizes.max}) { throw 'o Windows nao confirmou os tamanhos do arquivo de paginacao' }`;
    const r = await this._runMarked(`${snapshotBlock}\r\n${applyBlock}`, 90000);
    const before = parseDhSnapLines(r.out, 'DHSNAP');
    if (before.auto !== undefined && !DeepTweaksEngine.getExtra(PAGEFILE_EXTRA)) DeepTweaksEngine.saveExtra(PAGEFILE_EXTRA, before);
    if (!r.ok) return { ok: false, error: `Falha ao configurar o arquivo de paginação: ${r.error}` };
    return {
      ok: true,
      verified: true,
      requiresReboot: true,
      msg: auto
        ? 'Arquivo de paginação voltou a ser gerenciado automaticamente pelo Windows. Reinicie para concluir.'
        : `Arquivo de paginação fixo em ${sizes.init} MB (inicial) / ${sizes.max} MB (máximo) no drive do sistema, verificado. Reinicie para valer. Valores pequenos demais podem causar falta de memória virtual.`
    };
  }

  async revertPagefile() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    // The snapshot is cleared only after the restore succeeded: clearing it first lost the original sizes on any
    // failure (UAC cancelled...) and let setPagefile() snapshot the CURRENT custom sizes as if they were the original.
    const snap = DeepTweaksEngine.getExtra(PAGEFILE_EXTRA);
    const first = String(snap?.pf || '').split(';').filter(Boolean)[0];
    const m = /^(.+),(\d+),(\d+)$/.exec(first || '');
    const res = !snap || /^true$/i.test(String(snap.auto)) || !m
      ? await this.setPagefile('auto')
      : await this.setPagefile(Number(m[2]), Number(m[3]));
    if (res.ok) DeepTweaksEngine.clearExtra(PAGEFILE_EXTRA);
    return res;
  }

  async toggleHibernation(enable) {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const state = enable ? 'on' : 'off';
    const script = `& powercfg.exe /hibernate ${state} | Out-Null
DhCheck 'powercfg /hibernate ${state}'
$h = (Get-ItemProperty -Path 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Power' -Name HibernateEnabled).HibernateEnabled
Write-Output ('DHSTATE|' + $h)`;
    const r = await this._runMarked(script, 60000);
    if (!r.ok) return { ok: false, error: `Falha ao ${enable ? 'ativar' : 'desativar'} a hibernação: ${r.error}` };
    const now = /^DHSTATE\|(\d+)/m.exec(r.out)?.[1];
    if (now !== undefined && (now === '1') !== Boolean(enable)) return { ok: false, error: 'O Windows não confirmou a nova configuração de hibernação.' };
    return { ok: true, verified: true, msg: `Hibernação ${enable ? 'ativada' : 'desativada'} e verificada.${enable ? '' : ' hiberfil.sys removido; a Inicialização Rápida também deixa de funcionar.'}` };
  }

  async setExecutionPolicy(policy) {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    if (!isValidExecutionPolicy(policy)) return { ok: false, error: `Política inválida: ${String(policy).slice(0, 40)}` };
    const script = `Set-ExecutionPolicy -ExecutionPolicy ${policy} -Scope LocalMachine -Force
Set-ExecutionPolicy -ExecutionPolicy ${policy} -Scope CurrentUser -Force
Write-Output ('DHSTATE|' + (Get-ExecutionPolicy -Scope LocalMachine))`;
    const r = await this._runMarked(script, 60000);
    if (!r.ok) return { ok: false, error: `Falha ao alterar a política de execução: ${r.error}` };
    const now = /^DHSTATE\|(\w+)/m.exec(r.out)?.[1];
    if (now && now.toLowerCase() !== policy.toLowerCase()) return { ok: false, error: `O Windows manteve a política "${now}" (provavelmente definida por Diretiva de Grupo).` };
    const warn = policy === 'Bypass' || policy === 'Unrestricted' ? ' ATENÇÃO: esta política permite executar qualquer script sem verificação.' : '';
    return { ok: true, verified: true, msg: `Política de execução do PowerShell definida como ${policy} (verificada).${warn}` };
  }

  async toggleFeature(feature, enable = true) {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const featureMap = {
      wsl: 'Microsoft-Windows-Subsystem-Linux',
      hyperv: 'Microsoft-Hyper-V-All',
      sandbox: 'Containers-DisposableClientVM',
      vmplatform: 'VirtualMachinePlatform'
    };
    const featureName = featureMap[feature] || String(feature || '');
    if (!isValidFeatureName(featureName)) return { ok: false, error: 'Nome de recurso do Windows inválido.' };
    const q = psQuote(featureName);
    const action = enable
      ? `if ($f.State -ne 'Enabled') { $r = Enable-WindowsOptionalFeature -Online -FeatureName ${q} -All -NoRestart -ErrorAction Stop; if ($r.RestartNeeded) { Write-Output 'DHREBOOT|1' } }`
      : `if ($f.State -ne 'Disabled') { $r = Disable-WindowsOptionalFeature -Online -FeatureName ${q} -NoRestart -ErrorAction Stop; if ($r.RestartNeeded) { Write-Output 'DHREBOOT|1' } }`;
    const script = `$f = Get-WindowsOptionalFeature -Online -FeatureName ${q} -ErrorAction Stop
${action}
Write-Output ('DHSTATE|' + (Get-WindowsOptionalFeature -Online -FeatureName ${q}).State)`;
    const r = await this._runMarked(script, 300000);
    if (!r.ok) return { ok: false, error: `Falha ao ${enable ? 'habilitar' : 'desabilitar'} ${featureName}: ${r.error}` };
    const st = /^DHSTATE\|(\w+)/m.exec(r.out)?.[1] || '';
    const good = enable ? /^(Enabled|EnablePending)$/i.test(st) : /^(Disabled|DisablePending)$/i.test(st);
    if (!good) return { ok: false, error: `O recurso ${featureName} ficou em "${st || 'desconhecido'}".` };
    const reboot = /^DHREBOOT\|1/m.test(r.out) || /Pending/i.test(st);
    return { ok: true, verified: true, requiresReboot: reboot, msg: `Recurso ${featureName} ${enable ? 'habilitado' : 'desabilitado'} (estado: ${st}).${reboot ? ' Reinicie o Windows para concluir.' : ''}` };
  }

  /** Removes optional Windows capabilities (+ Recall when present). Names that are not installed are reported, not faked. */
  async removeCapabilitiesAndRecall() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const script = `$names = @('OneCoreUAP.OneSync','App.Support.QuickAssist','Hello.Face.18967','Hello.Face.Migration.18967','Hello.Face.20134','Microsoft.Windows.WordPad')
$caps = @(Get-WindowsCapability -Online -ErrorAction Stop)
foreach ($c in $caps) {
  $base = ($c.Name -split '~')[0]
  if (($names -contains $base) -and $c.State -eq 'Installed') {
    try { Remove-WindowsCapability -Online -Name $c.Name -ErrorAction Stop | Out-Null; Write-Output ('DHREM|' + $c.Name) }
    catch { Write-Output ('DHERR|' + $c.Name) }
  }
}
$rec = Get-WindowsOptionalFeature -Online -FeatureName Recall -ErrorAction SilentlyContinue
if ($rec -and $rec.State -eq 'Enabled') {
  try { Disable-WindowsOptionalFeature -Online -FeatureName Recall -Remove -NoRestart -ErrorAction Stop | Out-Null; Write-Output 'DHRECALL|removed' } catch { Write-Output 'DHRECALL|error' }
} elseif ($rec) { Write-Output 'DHRECALL|already' } else { Write-Output 'DHRECALL|absent' }`;
    const r = await this._runMarked(script, 600000);
    if (!r.ok) return { ok: false, error: `Falha ao remover componentes: ${r.error}` };
    const removed = [...r.out.matchAll(/^DHREM\|(.+)$/gm)].map((m) => m[1].trim());
    const errors = [...r.out.matchAll(/^DHERR\|(.+)$/gm)].map((m) => m[1].trim());
    const recall = /^DHRECALL\|(\w+)/m.exec(r.out)?.[1] || 'absent';
    if (removed.length || recall === 'removed') {
      const prevSnap = DeepTweaksEngine.getExtra(CAPS_EXTRA) || {};
      // Recall is recorded too, otherwise "Reverter" (advertised as restoring what was removed) never brought it back
      DeepTweaksEngine.saveExtra(CAPS_EXTRA, { removed: [...new Set([...(prevSnap.removed || []), ...removed])], recall: Boolean(prevSnap.recall) || recall === 'removed' });
    }
    const recallTxt = { removed: 'Recall removido', already: 'Recall já estava desativado', absent: 'Recall não existe neste Windows', error: 'Recall não pôde ser removido' }[recall] || recall;
    const parts = [];
    parts.push(removed.length ? `Removido(s): ${removed.map((n) => n.split('~')[0]).join(', ')}` : 'Nenhum dos componentes opcionais estava instalado');
    parts.push(recallTxt);
    if (removed.some((n) => /^Hello\.Face/i.test(n))) parts.push('Atenção: o login por reconhecimento facial (Windows Hello Face) deixa de funcionar');
    if (errors.length || recall === 'error') return { ok: false, error: `${parts.join('. ')}. Falharam: ${errors.map((n) => n.split('~')[0]).join(', ') || 'Recall'}.` };
    return { ok: true, verified: true, msg: `${parts.join('. ')}. Para reinstalar use "Reverter" (precisa de internet).` };
  }

  async restoreCapabilities() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const snap = DeepTweaksEngine.getExtra(CAPS_EXTRA);
    const names = (snap?.removed || []).filter(isValidCapabilityName);
    const recall = snap?.recall === true;
    if (!names.length && !recall) return { ok: false, error: 'Não há componentes removidos pelo DarkHub para reinstalar.' };
    const lines = names.map((n) => `Add-WindowsCapability -Online -Name ${psQuote(n)} -ErrorAction Stop | Out-Null\r\nWrite-Output ('DHADD|' + ${psQuote(n)})`);
    if (recall) lines.push("Enable-WindowsOptionalFeature -Online -FeatureName Recall -All -NoRestart -ErrorAction Stop | Out-Null\r\nWrite-Output 'DHRECALL|restored'");
    const r = await this._runMarked(lines.join('\r\n'), 900000);
    const added = [...r.out.matchAll(/^DHADD\|(.+)$/gm)].map((m) => m[1].trim());
    const recallBack = recall && /^DHRECALL\|restored/m.test(r.out);
    const left = names.filter((n) => !added.includes(n));
    const recallLeft = recall && !recallBack;
    if (!left.length && !recallLeft) DeepTweaksEngine.clearExtra(CAPS_EXTRA);
    else if (added.length || recallBack) DeepTweaksEngine.saveExtra(CAPS_EXTRA, { removed: left, recall: recallLeft });
    const total = names.length + (recall ? 1 : 0);
    const done = added.length + (recallBack ? 1 : 0);
    if (!r.ok) return { ok: false, error: `Falha ao reinstalar (${done}/${total} concluídos): ${r.error}` };
    const doneNames = [...added.map((n) => n.split('~')[0]), ...(recallBack ? ['Recall'] : [])];
    return { ok: true, requiresReboot: recallBack, msg: `${done} componente(s) reinstalado(s): ${doneNames.join(', ')}.${recallBack ? ' Reinicie o Windows para concluir o Recall.' : ''}` };
  }

  // ------------------------------------------------------------------ OneDrive / Explorer
  /**
   * Uninstalls OneDrive the supported way (OneDriveSetup.exe /uninstall) instead of deleting Windows system files,
   * removes its autostart entries and verifies the result. Local files in the OneDrive folder are NOT deleted, but
   * "online-only" placeholders can no longer be downloaded after the uninstall.
   */
  async deepCleanOneDrive() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const sysRoot = process.env.SystemRoot || 'C:\\Windows';
    const setup = [path.join(sysRoot, 'SysWOW64', 'OneDriveSetup.exe'), path.join(sysRoot, 'System32', 'OneDriveSetup.exe')].find((p) => fs.existsSync(p));
    const installedPaths = [
      process.env.LOCALAPPDATA && path.join(process.env.LOCALAPPDATA, 'Microsoft', 'OneDrive', 'OneDrive.exe'),
      path.join(process.env['ProgramFiles(x86)'] || 'C:\\Program Files (x86)', 'Microsoft OneDrive', 'OneDrive.exe'),
      path.join(process.env.ProgramFiles || 'C:\\Program Files', 'Microsoft OneDrive', 'OneDrive.exe')
    ].filter(Boolean);
    const stillInstalled = () => installedPaths.some((p) => fs.existsSync(p));

    const deleteRun = async () => {
      for (const v of ['OneDrive', 'OneDriveSetup']) {
        try { await runCommand('reg.exe', ['delete', 'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run', '/v', v, '/f'], { timeoutMs: 10000 }); } catch { /* value absent */ }
      }
    };

    if (!stillInstalled()) {
      await deleteRun();
      return { ok: true, changed: false, msg: 'O OneDrive já não está instalado (entradas de inicialização removidas).' };
    }
    if (!setup) return { ok: false, error: 'OneDriveSetup.exe não encontrado; use Configurações > Aplicativos para desinstalar o OneDrive.' };

    try { await runCommand('taskkill.exe', ['/F', '/IM', 'OneDrive.exe'], { timeoutMs: 15000 }); } catch { /* not running */ }
    try {
      await runCommand(setup, ['/uninstall'], { timeoutMs: 180000 });
    } catch (e) {
      return { ok: false, error: `O desinstalador do OneDrive falhou: ${e?.message ?? e}` };
    }
    for (let i = 0; i < 20 && stillInstalled(); i++) await new Promise((res) => setTimeout(res, 1000));
    await deleteRun();
    if (stillInstalled()) {
      return { ok: false, error: 'O OneDrive continua instalado (instalação para todos os usuários exige executar o DarkHub como administrador ou desinstalar em Configurações > Aplicativos).' };
    }
    return { ok: true, verified: true, msg: 'OneDrive desinstalado e removido da inicialização (verificado). Seus arquivos locais foram mantidos, mas arquivos "somente online" deixam de poder ser baixados. Nenhum arquivo do Windows foi apagado.' };
  }

  async restartExplorer() {
    if (process.platform !== 'win32') return NOT_WINDOWS;
    const ok = await DeepTweaksEngine.restartExplorer();
    if (!ok) return { ok: false, error: 'Não foi possível reiniciar o Windows Explorer.' };
    await new Promise((res) => setTimeout(res, 1500));
    try {
      const r = await runCommand('tasklist.exe', ['/FI', 'IMAGENAME eq explorer.exe', '/NH'], { timeoutMs: 10000 });
      if (!/explorer\.exe/i.test(r.stdout || '')) return { ok: false, error: 'O Explorer foi encerrado, mas não voltou a iniciar. Abra o Gerenciador de Tarefas > Executar nova tarefa > explorer.exe.' };
    } catch (e) {
      Logger.warn('SystemEngine', 'Falha ao verificar o Explorer', e);
    }
    return { ok: true, verified: true, msg: 'Windows Explorer reiniciado (processo confirmado em execução).' };
  }
}

export default new SystemEngine();
