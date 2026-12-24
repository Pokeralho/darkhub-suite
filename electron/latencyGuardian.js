import crypto from 'node:crypto'
import path from 'node:path'
import fs from 'node:fs/promises'
import { globalShortcut } from 'electron'
import { spawn } from 'node:child_process'
import os from 'node:os'
import net from 'node:net'
import ElevationHelper from './services/optimizer/ElevationHelper.js'
import { PS_SELECT_PRIMARY_ADAPTER } from './services/optimizer/activeAdapterPs.js'
import { CpuLoadTracker } from './services/CpuLoadTracker.js'
import ManagedProcessRegistry from './services/ManagedProcessRegistry.js'
import { encodePowerShellScript, powerShellArgsForEncodedScript } from './services/PowerShellRunner.js'
import { isSafeHost } from './services/network/hostValidation.js'
import nativeLatencyClient from './services/NativeLatencyClient.js'
import { launchTrackedGame, parseLaunchPayload } from './services/library/launchGame.js'
import { persistableUndo, writeUndoRecord, readUndoRecord, clearUndoRecord, normalizeTcpPrev, parseNetshTcpGlobal } from './services/latencyUndoStore.js'
import { dnsAutoScript, psQuote, PS_APPLY_MOUSE_SPI } from './services/optimizer/OptimizerUtils.js'

const PROCESS_OWNER = 'latencyGuardian'
const PRIORITY_NAMES = new Set(['idle', 'below_normal', 'normal', 'above_normal', 'high'])

/** The stable preset. Everything that touches the network or other apps is opt-in. */
export const DEFAULT_TWEAKS = Object.freeze({
  powerPlanHigh: true,
  timerResolution05: false,
  processPriorityHigh: true,
  disableFullscreenOptimizations: false,
  disableMouseAcceleration: true,
  gpuHighPerformance: false,
  qosForExe: false,
  disableNagle: false,
  tcpStack: false,
  killBackground: false,
  dnsCloudflare: false
})

export function normalizeTweaks(tweaks) {
  const t = tweaks && typeof tweaks === 'object' ? tweaks : {}
  return Object.fromEntries(Object.entries(DEFAULT_TWEAKS).map(([k, def]) => [k, t[k] === undefined ? def : Boolean(t[k])]))
}

/**
 * Busiest 3D engine, 0-100. The counter has one instance per process and engine: they are summed per engine (like
 * Task Manager) and the highest one wins. The number is printed with a dot whatever the Windows language is.
 */
export const PS_GPU_3D_USAGE = `
$ErrorActionPreference='Stop'
$c = Get-Counter -Counter '\\GPU Engine(*engtype_3D)\\Utilization Percentage' -ErrorAction SilentlyContinue
$sum = @{}
foreach ($s in @($c.CounterSamples)) {
  if ($null -eq $s) { continue }
  $k = $s.InstanceName -replace '^pid_\\d+_', ''
  $sum[$k] = [double]$sum[$k] + [double]$s.CookedValue
}
if ($sum.Count -eq 0) { '' } else {
  [Math]::Round([double]($sum.Values | Measure-Object -Maximum).Maximum, 1).ToString([Globalization.CultureInfo]::InvariantCulture)
}
`

function now() {
  return Date.now()
}

function clampInt(v, min, max, fallback) {
  const n = Number(v)
  if (!Number.isFinite(n)) return fallback
  return Math.max(min, Math.min(max, Math.trunc(n)))
}

function stablePolicyName(prefix, exePath) {
  const h = crypto.createHash('sha1').update(String(exePath)).digest('hex').slice(0, 10)
  return `${prefix}-${h}`
}

function safeJsonParse(text, fallback) {
  try {
    const v = JSON.parse(String(text ?? '').trim() || 'null')
    return v ?? fallback
  } catch {
    return fallback
  }
}

// psQuote also doubles the typographic quotes (U+2018..U+201B) that PowerShell accepts as delimiters: values here
// come from game paths and from the undo file in userData
function psSingleQuote(value) {
  return psQuote(value)
}

function encodedPowerShellArgs(script) {
  return powerShellArgsForEncodedScript(encodePowerShellScript(script))
}

function isSafePingHost(host) {
  // shared validator (services/network/hostValidation.js): also refuses a leading "-", read by ping.exe as an option
  return isSafeHost(String(host ?? ''))
}

export function registerLatencyGuardian(deps) {
  const {
    app,
    ipcMain,
    si,
    runCommand,
    runPowerShell,
    stripBom,
    getActiveAdapterName,
    getLibraryStore,
    BrowserWindow
  } = deps

  const broadcastEvent = (channel, payload) => {
    if (!BrowserWindow) return
    BrowserWindow.getAllWindows().forEach(win => {
      if (!win.isDestroyed()) win.webContents.send(channel, payload)
    })
  }

  const configPath = path.join(app.getPath('userData'), 'latency.json')
  // what Ultra mode changed, so a run that ends with Ultra still on is reverted by the next one
  const undoPath = path.join(app.getPath('userData'), 'latency-undo.json')

  let config = {
    enabled: false,
    auto: false,
    hotkey: 'Ctrl+F1',
    gameExePath: '',
    pingHost: '1.1.1.1',
    overlayEnabled: false,
    shieldEnabled: false,
    shieldDeltaMs: 30,
    shieldMinMs: 80,
    shieldBeep: false,
    smartCleanMinutes: 0,
    smartCleanDuringGaming: false,
    gpuPollingEnabled: false,
    tweaks: { ...DEFAULT_TWEAKS }
  }

  let state = {
    ultraEnabled: false,
    // tweaks a previous disable could not put back; kept (and on disk) until a retry works
    restoreFailed: [],
    lastError: null,
    appliedAt: null,
    game: null,
    undo: {}
  }

  let timers = {
    loop: null,
    ping: null,
    smartClean: null,
    gpu: null
  }

  let metrics = {
    ts: null,
    pingMs: null,
    cpuPct: null,
    ramPct: null,
    gpuPct: null
  }

  let timerResolutionProc = null
  let launchedGame = null

  // The fallback timer-lock PowerShell loops forever; never let it outlive the app.
  process.once('exit', () => {
    try { timerResolutionProc?.kill() } catch {}
  })

  async function loadConfig() {
    try {
      const raw = await fs.readFile(configPath, 'utf8')
      const parsed = JSON.parse(raw)
      config = {
        ...config,
        ...(parsed && typeof parsed === 'object' ? parsed : {})
      }
      normalizeConfig()
    } catch {}
  }

  function normalizeConfig() {
    if (typeof config.hotkey !== 'string') config.hotkey = 'Ctrl+F1'
    config.hotkey = config.hotkey.trim()
    if (typeof config.gameExePath !== 'string') config.gameExePath = ''
    if (typeof config.pingHost !== 'string') config.pingHost = '1.1.1.1'
    config.pingHost = config.pingHost.trim() || '1.1.1.1'
    config.overlayEnabled = Boolean(config.overlayEnabled)
    config.shieldEnabled = Boolean(config.shieldEnabled)
    config.shieldBeep = Boolean(config.shieldBeep)
    config.shieldDeltaMs = clampInt(config.shieldDeltaMs, 5, 300, 30)
    config.shieldMinMs = clampInt(config.shieldMinMs, 10, 500, 80)
    config.smartCleanMinutes = clampInt(config.smartCleanMinutes, 0, 240, 0)
    config.smartCleanDuringGaming = Boolean(config.smartCleanDuringGaming)
    config.gpuPollingEnabled = Boolean(config.gpuPollingEnabled)

    config.tweaks = normalizeTweaks(config.tweaks)
  }

  async function saveConfig() {
    await fs.writeFile(configPath, JSON.stringify(config, null, 2), 'utf8')
  }

  let processSnapshotCache = { ts: 0, list: [] }
  const PROCESS_SNAPSHOT_TTL_MS = 1200

  async function getProcessSnapshot() {
    const nowTs = Date.now()
    if (nowTs - processSnapshotCache.ts < PROCESS_SNAPSHOT_TTL_MS) {
      return processSnapshotCache.list
    }
    const proc = await si.processes()
    const list = Array.isArray(proc?.list) ? proc.list : []
    processSnapshotCache = { ts: nowTs, list }
    return list
  }

  async function findGameProcess() {

    const exe = String(config.gameExePath ?? '').trim()
    if (!exe) return null

    const list = await getProcessSnapshot()
    const normalized = exe.toLowerCase()
    const exeName = path.basename(normalized)
    const hit =
      list.find((p) => typeof p?.path === 'string' && p.path.toLowerCase() === normalized) ||
      list.find((p) => typeof p?.path === 'string' && path.basename(p.path.toLowerCase()) === exeName) ||
      list.find((p) => typeof p?.name === 'string' && String(p.name).toLowerCase() === exeName)
    if (!hit) return null
    return { pid: hit.pid, name: hit.name, path: hit.path }
  }

  /** "Power plan personality" of a scheme (1 = high performance family). Locale independent; null when unreadable. */
  async function powerPlanPersonality(guid) {
    const r = await runCommand('powercfg', ['/qh', guid, 'SUB_NONE', '245d8541-3943-4422-b025-13a784f679b7'], { timeoutMs: 15000 }).catch(() => null)
    const values = String(r?.stdout ?? '').match(/0x[0-9a-fA-F]{8}\b/g) ?? []
    return r?.code === 0 && values.length >= 2 ? Number.parseInt(values[values.length - 2], 16) : null
  }

  async function setPowerPlanHighPerformance() {

    const { code, stdout, stderr } = await runCommand('powercfg', ['/getactivescheme'], { timeoutMs: 15000 })
    if (code !== 0) throw new Error(stderr || `powercfg exited with code ${code}`)
    const prev = String(stdout ?? '').trim()
    // Ultimate Performance and DarkOS' own plan are already in this family and go further than the stock
    // "High performance" one: switching would be a downgrade.
    const guid = prev.match(/[0-9a-fA-F-]{36}/)?.[0]
    if (guid && await powerPlanPersonality(guid) === 1) return { kept: true, verified: true }

    const set = await runCommand('powercfg', ['/setactive', 'SCHEME_MIN'], { timeoutMs: 15000 })
    if (set.code !== 0) throw new Error(set.stderr || `powercfg exited with code ${set.code}`)

    const check = await runCommand('powercfg', ['/getactivescheme'], { timeoutMs: 15000 }).catch(() => null)
    const verified = /SCHEME_MIN|8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c/i.test(String(check?.stdout ?? ''))
    return { prev, verified }
  }

  async function restorePowerPlan(prev) {
    const m = String(prev ?? '').match(/([0-9a-fA-F-]{36})/)
    if (!m) return
    const r = await runCommand('powercfg', ['/setactive', m[1]], { timeoutMs: 15000 })
    if (r.code === 0) return
    // the plan may have been deleted meanwhile: then there is nothing left to go back to
    const list = await runCommand('powercfg', ['/list'], { timeoutMs: 15000 }).catch(() => null)
    if (list?.code === 0 && !String(list.stdout).toLowerCase().includes(m[1].toLowerCase())) return
    throw new Error(r.stderr || `powercfg exited with code ${r.code}`)
  }

  /** Restores only count when the script really succeeded: a refused UAC prompt must not look like a revert. */
  async function mustRun(promise, fallbackError) {
    const r = await promise
    if (r?.code !== 0) throw new Error(String(r?.stderr || '').trim() || fallbackError)
    return r
  }

  /** Since Windows 10 2004 a timer request only affects the process that made it, unless this value is 1. */
  async function globalTimerRequestsOn() {
    const r = await runPowerShell(`(Get-ItemProperty -LiteralPath 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\kernel' -Name GlobalTimerResolutionRequests -ErrorAction SilentlyContinue).GlobalTimerResolutionRequests`, { timeoutMs: 8000 }).catch(() => null)
    return r?.code === 0 && String(stripBom(r.stdout ?? '')).trim() === '1'
  }

  async function startTimerResolution05ms() {

    try {
      const res = await nativeLatencyClient.lockTimer(5000)
      if (res && res.locked) {
        state.timerResolutionInfo = res
        return
      }
    } catch {}

    if (timerResolutionProc) return
    const ps = `
      $ErrorActionPreference='Stop'
      Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class NtTimer {
  [DllImport("ntdll.dll")] public static extern int NtSetTimerResolution(uint Desired, bool Set, out uint Current);
}
"@
      $cur=0
      [void][NtTimer]::NtSetTimerResolution(5000, $true, [ref]$cur)
      while($true){ Start-Sleep -Milliseconds 2000 }
    `
    const proc = spawn('powershell.exe', encodedPowerShellArgs(ps), { windowsHide: true, stdio: 'ignore' })
    timerResolutionProc = proc
    const clear = () => {
      if (timerResolutionProc === proc) timerResolutionProc = null
    }
    proc.on('exit', clear)
    // Unhandled 'error' (spawn failure) would otherwise crash the main process.
    proc.on('error', clear)
  }

  async function stopTimerResolution() {
    try {
      await nativeLatencyClient.unlockTimer()
    } catch {}
    if (!timerResolutionProc) return
    try {
      timerResolutionProc.kill()
    } catch {}
    timerResolutionProc = null
  }

  /** Raises the game to High and returns the priority it had, so disabling Ultra can put it back. */
  async function setGamePriorityHigh(pid) {

    try {
      const res = await nativeLatencyClient.boostProcess(pid, { priority: 'high' })
      if (res && res.priority_ok) return PRIORITY_NAMES.has(res.prev_priority) ? res.prev_priority : 'normal'
    } catch {}

    const ps = `
      $ErrorActionPreference='Stop'
      $p = Get-Process -Id ${Number(pid)} -ErrorAction Stop
      [string]$p.PriorityClass
      $p.PriorityClass = 'High'
    `
    const { code, stdout, stderr } = await runPowerShell(ps, { timeoutMs: 8000 })
    if (code !== 0) throw new Error(stderr || 'Falha ao definir prioridade do jogo')
    const prev = String(stripBom(stdout ?? '')).trim().replace(/([a-z])([A-Z])/g, '$1_$2').toLowerCase()
    return PRIORITY_NAMES.has(prev) ? prev : 'normal'
  }

  function pidAlive(pid) {
    try { process.kill(pid, 0); return true } catch (e) { return e?.code === 'EPERM' }
  }

  async function boostGame(game) {
    const prev = await setGamePriorityHigh(game.pid)
    state.boosted = { pid: game.pid, name: game.name, prev }
    ManagedProcessRegistry.claim(game.pid, PROCESS_OWNER)
  }

  async function restoreGamePriority() {
    const b = state.boosted
    state.boosted = null
    ManagedProcessRegistry.releaseAllBy(PROCESS_OWNER)
    if (!b || b.prev === 'high' || !pidAlive(b.pid)) return
    // the pid must still belong to the game, not to a program that reused the number
    processSnapshotCache = { ts: 0, list: [] }
    const live = (await getProcessSnapshot()).find((p) => p.pid === b.pid)
    if (!live || String(live.name).toLowerCase() !== String(b.name).toLowerCase()) return
    if (await nativeLatencyClient.setPriority(b.pid, b.prev).catch(() => false)) return
    const cls = b.prev.replace(/(^|_)([a-z])/g, (_m, _u, c) => c.toUpperCase())
    await mustRun(runPowerShell(`$ErrorActionPreference='Stop'; (Get-Process -Id ${Number(b.pid)}).PriorityClass = '${cls}'`, { timeoutMs: 8000 }), 'Falha ao restaurar a prioridade do jogo')
  }

  let lastPriorityCheck = 0
  let priorityFailedPid = null
  /** Ultra can be turned on before the game opens (or the game restarted): the priority follows the running process. */
  async function applyPendingPriority(force = false) {
    if (!state.ultraEnabled || !state.priorityRequested) return
    if (state.boosted && pidAlive(state.boosted.pid)) return
    if (!force && now() - lastPriorityCheck < 5000) return
    lastPriorityCheck = now()
    const game = await findGameProcess()
    const setPrio = (status, error) => { state.lastApplied = { ...state.lastApplied, processPriorityHigh: { status, ...(error ? { error } : {}) } } }
    if (!game) {
      if (state.boosted) {
        state.boosted = null
        state.game = null
        ManagedProcessRegistry.releaseAllBy(PROCESS_OWNER)
        setPrio('skipped', 'waiting-for-game')
      }
      return
    }
    state.game = game
    if (!force && game.pid === priorityFailedPid) return
    try {
      await boostGame(game)
      priorityFailedPid = null
      setPrio('ok')
    } catch (e) {
      priorityFailedPid = game.pid
      setPrio('failed', String(e?.message ?? e))
    }
  }

  async function setDisableFullscreenOptimizations(exePath) {

    const key = 'HKCU\\Software\\Microsoft\\Windows NT\\CurrentVersion\\AppCompatFlags\\Layers'
    const name = psSingleQuote(exePath)
    const psRead = `
      $ErrorActionPreference='SilentlyContinue'
      $k='${key}'
      $n=${name}
      $item = Get-ItemProperty -Path "Registry::$k" -Name $n -ErrorAction SilentlyContinue
      $v = if ($null -eq $item) { $null } else { $item.PSObject.Properties[$n].Value }
      if ($null -eq $v) { '' } else { $v }
    `
    const { code: c1, stdout: o1 } = await runPowerShell(psRead, { timeoutMs: 8000 })
    const prev = c1 === 0 ? String(stripBom(o1)).trim() : ''
    // keep the user's other compatibility flags (RUNASADMIN, HIGHDPIAWARE...)
    const flags = prev.split(/\s+/).filter((f) => f && f !== '~' && f !== 'DISABLEDXMAXIMIZEDWINDOWEDMODE')
    const next = ['~', ...flags, 'DISABLEDXMAXIMIZEDWINDOWEDMODE'].join(' ')

    const psWrite = `
      $ErrorActionPreference='Stop'
      if (-not (Test-Path -LiteralPath "Registry::${key}")) { New-Item -Path "Registry::${key}" -Force | Out-Null }
      Set-ItemProperty -Path "Registry::${key}" -Name ${name} -Value ${psSingleQuote(next)} -Force
    `
    const { code: c2, stderr: e2 } = await runPowerShell(psWrite, { timeoutMs: 8000 })
    if (c2 !== 0) throw new Error(e2 || 'Falha ao desativar Fullscreen Optimizations')
    return { prev }
  }

  async function restoreFullscreenOptimizations(exePath, prev) {
    const key = 'HKCU\\Software\\Microsoft\\Windows NT\\CurrentVersion\\AppCompatFlags\\Layers'
    const p = String(prev ?? '').trim()
    if (!p) {
      const psDel = `
        $ErrorActionPreference='SilentlyContinue'
        Remove-ItemProperty -Path "Registry::${key}" -Name ${psSingleQuote(exePath)} -ErrorAction SilentlyContinue
      `
      await mustRun(runPowerShell(psDel, { timeoutMs: 8000 }), 'Falha ao restaurar o registro')
      return
    }
    const psWrite = `
      $ErrorActionPreference='Stop'
      if (-not (Test-Path -LiteralPath "Registry::${key}")) { New-Item -Path "Registry::${key}" -Force | Out-Null }
      Set-ItemProperty -Path "Registry::${key}" -Name ${psSingleQuote(exePath)} -Value ${psSingleQuote(p)} -Force
    `
    await mustRun(runPowerShell(psWrite, { timeoutMs: 8000 }), 'Falha ao restaurar o registro')
  }

  async function setMouseAccelerationDisabled() {

    const key = 'HKCU\\Control Panel\\Mouse'
    const psRead = `
      $ErrorActionPreference='SilentlyContinue'
      $p = Get-ItemProperty -Path "Registry::${key}" -ErrorAction SilentlyContinue
      [PSCustomObject]@{
        MouseSpeed = $p.MouseSpeed
        MouseThreshold1 = $p.MouseThreshold1
        MouseThreshold2 = $p.MouseThreshold2
      } | ConvertTo-Json -Compress
    `
    const { code: c1, stdout: o1 } = await runPowerShell(psRead, { timeoutMs: 8000 })
    const prev = c1 === 0 ? safeJsonParse(stripBom(o1), {}) : {}

    const psWrite = `
      $ErrorActionPreference='Stop'
      Set-ItemProperty -Path "Registry::${key}" -Name 'MouseSpeed' -Value '0' -Force
      Set-ItemProperty -Path "Registry::${key}" -Name 'MouseThreshold1' -Value '0' -Force
      Set-ItemProperty -Path "Registry::${key}" -Name 'MouseThreshold2' -Value '0' -Force
${PS_APPLY_MOUSE_SPI}
    `
    const { code: c2, stderr: e2 } = await runPowerShell(psWrite, { timeoutMs: 15000 })
    if (c2 !== 0) {
      await restoreMouseAcceleration(prev).catch(() => {})
      throw new Error(e2 || 'Falha ao desativar aceleração do mouse')
    }
    return { prev, verified: true }
  }

  async function restoreMouseAcceleration(prev) {
    const key = 'HKCU\\Control Panel\\Mouse'
    const ms = prev?.MouseSpeed ?? '1'
    const t1 = prev?.MouseThreshold1 ?? '6'
    const t2 = prev?.MouseThreshold2 ?? '10'
    const ps = `
      $ErrorActionPreference='Stop'
      Set-ItemProperty -Path "Registry::${key}" -Name 'MouseSpeed' -Value ${psSingleQuote(ms)} -Force
      Set-ItemProperty -Path "Registry::${key}" -Name 'MouseThreshold1' -Value ${psSingleQuote(t1)} -Force
      Set-ItemProperty -Path "Registry::${key}" -Name 'MouseThreshold2' -Value ${psSingleQuote(t2)} -Force
${PS_APPLY_MOUSE_SPI}
    `
    await mustRun(runPowerShell(ps, { timeoutMs: 15000 }), 'Falha ao restaurar a aceleração do mouse')
  }

  async function setGpuHighPerformancePreference(exePath) {

    const key = 'HKCU\\Software\\Microsoft\\DirectX\\UserGpuPreferences'
    const name = String(exePath)
    const psName = psSingleQuote(name)
    const psRead = `
      $ErrorActionPreference='SilentlyContinue'
      $n = ${psName}
      $p = (Get-ItemProperty -Path "Registry::${key}" -Name $n -ErrorAction SilentlyContinue)
      if ($null -eq $p) { '' } else { $p.PSObject.Properties[$n].Value }
    `
    const { code: c1, stdout: o1 } = await runPowerShell(psRead, { timeoutMs: 8000 })
    const prev = c1 === 0 ? String(stripBom(o1)).trim() : ''
    // the same value also holds other per-app graphics switches (Auto HDR, windowed optimizations): keep them
    const others = prev.split(';').filter((x) => x && !/^GpuPreference=/i.test(x))
    const next = [...others, 'GpuPreference=2'].join(';') + ';'

    const psWrite = `
      $ErrorActionPreference='Stop'
      if (-not (Test-Path -LiteralPath "Registry::${key}")) { New-Item -Path "Registry::${key}" -Force | Out-Null }
      Set-ItemProperty -Path "Registry::${key}" -Name ${psName} -Value ${psSingleQuote(next)} -Force
    `
    const { code: c2, stderr: e2 } = await runPowerShell(psWrite, { timeoutMs: 8000 })
    if (c2 !== 0) throw new Error(e2 || 'Falha ao forçar GPU em High Performance')
    return { prev }
  }

  async function restoreGpuPreference(exePath, prev) {
    const key = 'HKCU\\Software\\Microsoft\\DirectX\\UserGpuPreferences'
    const p = String(prev ?? '').trim()
    if (!p) {
      const psDel = `
        $ErrorActionPreference='SilentlyContinue'
        Remove-ItemProperty -Path "Registry::${key}" -Name ${psSingleQuote(exePath)} -ErrorAction SilentlyContinue
      `
      await mustRun(runPowerShell(psDel, { timeoutMs: 8000 }), 'Falha ao restaurar o registro')
      return
    }
    const psWrite = `
      $ErrorActionPreference='Stop'
      if (-not (Test-Path -LiteralPath "Registry::${key}")) { New-Item -Path "Registry::${key}" -Force | Out-Null }
      Set-ItemProperty -Path "Registry::${key}" -Name ${psSingleQuote(exePath)} -Value ${psSingleQuote(p)} -Force
    `
    await mustRun(runPowerShell(psWrite, { timeoutMs: 8000 }), 'Falha ao restaurar o registro')
  }

  async function applyDnsCloudflareWithUndo() {

    const adapter = await getActiveAdapterName()
    if (!adapter) throw new Error('Active network adapter not found')
    const psRead = `
      $ErrorActionPreference='Stop'
      $a=${psSingleQuote(adapter)}
      $s = Get-DnsClientServerAddress -InterfaceAlias $a -AddressFamily IPv4
      # servers handed out by DHCP are not a static list: an empty "prev" makes the revert go back to DHCP
      # (-ResetServerAddresses) instead of pinning today's DHCP servers as static ones
      $ifGuid = ([string](Get-NetAdapter -Name $a).InterfaceGuid).Trim('{}')
      $static = [string](Get-ItemProperty -LiteralPath "HKLM:\\SYSTEM\\CurrentControlSet\\Services\\Tcpip\\Parameters\\Interfaces\\{$ifGuid}" -Name NameServer -ErrorAction SilentlyContinue).NameServer
      $list = @()
      if ($static.Trim()) { $list = @($s.ServerAddresses) }
      [PSCustomObject]@{ adapter=$a; servers=@($list) } | ConvertTo-Json -Compress
    `
    const { code: c1, stdout: o1, stderr: e1 } = await runPowerShell(psRead, { timeoutMs: 12000 })
    if (c1 !== 0) throw new Error(e1 || 'Failed to read DNS servers')
    const before = safeJsonParse(stripBom(o1), {})
    const prev = Array.isArray(before?.servers) ? before.servers : []

    const psApply = `
      $ErrorActionPreference='Stop'
      $a=${psSingleQuote(adapter)}
      Set-DnsClientServerAddress -InterfaceAlias $a -ServerAddresses @('1.1.1.1','1.0.0.1')
    `
    const { code: c2, stderr: e2 } = await runPowerShell(psApply, { timeoutMs: 12000 })
    if (c2 !== 0) throw new Error(e2 || 'Failed to apply DNS servers')
    await runCommand('ipconfig', ['/flushdns'], { timeoutMs: 8000 }).catch(() => {})

    const psVerify = `
      $ErrorActionPreference='SilentlyContinue'
      $a=${psSingleQuote(adapter)}
      (Get-DnsClientServerAddress -InterfaceAlias $a -AddressFamily IPv4).ServerAddresses -join ','
    `
    const verifyRes = await runPowerShell(psVerify, { timeoutMs: 8000 })
    const currentServers = String(stripBom(verifyRes.stdout ?? '')).trim()
    const verified = currentServers.includes('1.1.1.1')

    return { adapter, prev, verified }
  }

  async function restoreDns(adapter, prevServers) {
    const prev = Array.isArray(prevServers) ? prevServers : []
    if (prev.length === 0) {
      const ps = `
        $ErrorActionPreference='Stop'
        ${dnsAutoScript(adapter)}
      `
      await mustRun(runPowerShell(ps, { timeoutMs: 12000 }), `Falha ao restaurar o DNS de ${adapter}`)
      return
    }
    const safeServers = prev.map(psSingleQuote).join(',')
    const ps = `
      $ErrorActionPreference='Stop'
      $a=${psSingleQuote(adapter)}
      Set-DnsClientServerAddress -InterfaceAlias $a -ServerAddresses @(${safeServers})
    `
    await mustRun(runPowerShell(ps, { timeoutMs: 12000 }), `Falha ao restaurar o DNS de ${adapter}`)
  }

  async function setQosForExe(exePath) {

    const name = stablePolicyName('DarkHub-ULLM', exePath)
    const ps = `
      $ErrorActionPreference='Stop'
      $name=${psSingleQuote(name)}
      $app=${psSingleQuote(exePath)}
      $existing = Get-NetQosPolicy -Name $name -ErrorAction SilentlyContinue
      if ($null -eq $existing) {
        New-NetQosPolicy -Name $name -AppPathNameMatchCondition $app -DSCPAction 46 -NetworkProfile All | Out-Null
      }
      $name
    `
    const { code, stdout, stderr } = await ElevationHelper.runElevatedPowerShell(ps, { timeoutMs: 20000 })
    if (code !== 0) throw new Error(stderr || 'Falha ao aplicar QoS (requer Admin)')

    const verify = await runPowerShell(
      `(Get-NetQosPolicy -Name ${psSingleQuote(name)} -ErrorAction SilentlyContinue) -ne $null`,
      { timeoutMs: 8000 }
    )
    const verified = String(stripBom(verify.stdout) ?? '').trim().toLowerCase() === 'true'
    return { policyName: String(stripBom(stdout)).trim() || name, verified }
  }

  async function removeQosPolicy(policyName) {
    const ps = `
      $ErrorActionPreference='Stop' # with SilentlyContinue the throw below is swallowed and the exit code is 0
      Remove-NetQosPolicy -Name ${psSingleQuote(policyName)} -Confirm:$false -ErrorAction SilentlyContinue
      if (Get-NetQosPolicy -Name ${psSingleQuote(policyName)} -ErrorAction SilentlyContinue) { throw 'A politica de QoS continua ativa' }
    `
    await mustRun(ElevationHelper.runElevatedPowerShell(ps, { timeoutMs: 15000 }), 'Falha ao remover a política de QoS')
  }

  async function setNagleDisabledOnActiveInterface() {

    const psRead = `
      $ErrorActionPreference='Stop'
      ${PS_SELECT_PRIMARY_ADAPTER}
      if ($null -eq $a) { throw 'Active network adapter not found' }
      # InterfaceGuid already comes as "{...}": wrapping it again wrote to a non-existent "{{...}}" key (no effect)
      $guid = ([string](Get-NetAdapter -Name $a.Name).InterfaceGuid).Trim('{}')
      $k = "HKLM:\\SYSTEM\\CurrentControlSet\\Services\\Tcpip\\Parameters\\Interfaces\\{$guid}"
      if (-not (Test-Path -LiteralPath $k)) { throw "Tcpip interface key not found: $k" }
      [PSCustomObject]@{
        key = $k
        TcpAckFrequency = (Get-ItemProperty -Path $k -Name TcpAckFrequency -ErrorAction SilentlyContinue).TcpAckFrequency
        TCPNoDelay = (Get-ItemProperty -Path $k -Name TCPNoDelay -ErrorAction SilentlyContinue).TCPNoDelay
        TcpDelAckTicks = (Get-ItemProperty -Path $k -Name TcpDelAckTicks -ErrorAction SilentlyContinue).TcpDelAckTicks
      } | ConvertTo-Json -Compress
    `
    const readRes = await runPowerShell(psRead, { timeoutMs: 12000 })
    if (readRes.code !== 0) throw new Error(readRes.stderr || 'Falha ao localizar adaptador de rede ativo')
    const prev = safeJsonParse(stripBom(readRes.stdout), {})
    const key = prev?.key
    if (!key) throw new Error('Falha ao localizar chave de registro do adaptador')

    const psWrite = `
      $ErrorActionPreference='Stop'
      $k = ${psSingleQuote(key)}
      if (-not (Test-Path -LiteralPath $k)) { throw "Tcpip interface key not found: $k" }
      Set-ItemProperty -Path $k -Name TcpAckFrequency -Type DWord -Value 1 -Force
      Set-ItemProperty -Path $k -Name TCPNoDelay -Type DWord -Value 1 -Force
      Set-ItemProperty -Path $k -Name TcpDelAckTicks -Type DWord -Value 0 -Force
    `
    const { code, stderr } = await ElevationHelper.runElevatedPowerShell(psWrite, { timeoutMs: 15000 })
    if (code !== 0) throw new Error(stderr || 'Falha ao desativar Nagle (requer Admin)')

    const psVerify = `
      $ErrorActionPreference='SilentlyContinue'
      $k = ${psSingleQuote(key)}
      [PSCustomObject]@{
        TcpAckFrequency = (Get-ItemProperty -Path $k -Name TcpAckFrequency -ErrorAction SilentlyContinue).TcpAckFrequency
        TCPNoDelay = (Get-ItemProperty -Path $k -Name TCPNoDelay -ErrorAction SilentlyContinue).TCPNoDelay
      } | ConvertTo-Json -Compress
    `
    const verifyRes = await runPowerShell(psVerify, { timeoutMs: 8000 })
    const after = verifyRes.code === 0 ? safeJsonParse(stripBom(verifyRes.stdout), {}) : {}
    const verified = Number(after?.TcpAckFrequency) === 1 && Number(after?.TCPNoDelay) === 1

    return { ...prev, verified }
  }

  async function restoreNagle(prev) {
    const key = prev?.key
    if (!key) return
    const names = ['TcpAckFrequency', 'TCPNoDelay', 'TcpDelAckTicks']
    const k = psSingleQuote(key)
    // an interface that is gone (removed adapter) has nothing to restore
    const psParts = [`$ErrorActionPreference='Stop'`, `if (Test-Path -LiteralPath ${k}) {`]
    for (const n of names) {
      const v = prev?.[n]
      const name = psSingleQuote(n)
      if (v === undefined || v === null || v === '') {
        psParts.push(`if ($null -ne (Get-ItemProperty -LiteralPath ${k} -Name ${name} -ErrorAction SilentlyContinue)) { Remove-ItemProperty -LiteralPath ${k} -Name ${name} }`)
      } else {
        psParts.push(`Set-ItemProperty -LiteralPath ${k} -Name ${name} -Type DWord -Value ${Number(v)} -Force`)
      }
    }
    psParts.push('}')
    await mustRun(ElevationHelper.runElevatedPowerShell(psParts.join('\n'), { timeoutMs: 15000 }), 'Falha ao restaurar o Nagle (requer Admin)')
  }

  async function readGlobalTcpStack() {
    const r = await runCommand('netsh', ['int', 'tcp', 'show', 'global'], { timeoutMs: 10000 }).catch(() => null)
    return r?.code === 0 ? parseNetshTcpGlobal(r.stdout) : null
  }

  /** Runs `netsh int tcp set global` for each pair and throws naming the ones Windows refused. */
  async function setGlobalTcp(pairs) {
    const ps = `
      $ErrorActionPreference='Continue'
      $refused=@()
      ${pairs.map(([k, v]) => `netsh int tcp set global ${k}=${v} | Out-Null; if ($LASTEXITCODE -ne 0) { $refused += '${k}' }`).join('\n      ')}
      $global:LASTEXITCODE = 0
      if ($refused.Count -gt 0) { throw ('netsh recusou: ' + ($refused -join ', ')) }
    `
    await mustRun(ElevationHelper.runElevatedPowerShell(ps, { timeoutMs: 20000 }), 'Falha ao alterar a pilha TCP (requer Admin)')
  }

  const TCP_TARGET = { timestamps: 'disabled', ecncapability: 'disabled', rss: 'enabled', rsc: 'disabled', maxsynretransmissions: 2, fastopen: 'enabled' }

  async function optimizeGlobalTcpStack() {
    // read from the source that is about to be written, otherwise the revert restores something else
    const before = await readGlobalTcpStack()
    if (!before) throw new Error('Não foi possível ler a configuração TCP atual')
    const rscPrev = before.rsc
    const prev = normalizeTcpPrev(before)
    try {
      await setGlobalTcp(Object.entries(TCP_TARGET))
    } catch (e) {
      const current = await readGlobalTcpStack()
      if (JSON.stringify(current) !== JSON.stringify(before)) await restoreGlobalTcpStack(rscPrev, prev).catch(() => {})
      throw e
    }
    const after = await readGlobalTcpStack()
    const verified = Boolean(after) && after.timestamps === 'disabled' && after.ecn === 'disabled' && after.rss === 'enabled' &&
      after.rsc === 'disabled' && after.maxSyn === 2
    return { optimized: true, rscPrev, prev, verified }
  }

  async function restoreGlobalTcpStack(rscPrev, prevIn) {
    const rsc = rscPrev === 'enabled' || rscPrev === 'disabled' ? rscPrev : 'default'
    const prev = normalizeTcpPrev(prevIn) || {}
    // records written before the previous values were kept: Windows' own defaults (SYN retries: 4)
    const pairs = [
      ['timestamps', prev.timestamps || 'default'],
      ['ecncapability', prev.ecn || 'default'],
      ['rsc', rsc],
      ['maxsynretransmissions', prev.maxSyn || 4],
      ['fastopen', prev.fastopen || 'default']
    ]
    if (prev.rss) pairs.push(['rss', prev.rss])
    await setGlobalTcp(pairs)
  }

  async function killBackgroundProcesses() {

    const names = ['OneDrive', 'GameBar', 'XboxAppServices', 'SearchApp', 'Cortana']
    const ps = `
      $ErrorActionPreference='SilentlyContinue'
      $killed=@()
      ${names.map((n) => `Get-Process -Name '${n}' -ErrorAction SilentlyContinue | ForEach-Object { try { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue; $killed += $_.Name } catch {} }`).join('\n')}
      $killed | ConvertTo-Json -Compress
    `
    const { code, stdout } = await runPowerShell(ps, { timeoutMs: 12000 })
    if (code !== 0) return { killed: [] }
    // ConvertTo-Json emits a bare string (not an array) for a single item.
    const parsed = safeJsonParse(stripBom(stdout), [])
    return { killed: Array.isArray(parsed) ? parsed : typeof parsed === 'string' ? [parsed] : [] }
  }

  // ultraEnable/ultraDisable run many slow PowerShell steps. The 1.5 s auto loop,
  // the hotkey and IPC could interleave them, so a second enable would snapshot
  // already-tweaked values as "prev" and the restore would never return the
  // original power plan / registry values. Serialize every transition.
  let transitionChain = Promise.resolve()
  function serializeTransition(fn) {
    const run = transitionChain.then(fn, fn)
    transitionChain = run.catch(() => {})
    return run
  }

  function ultraEnable(...args) {
    return serializeTransition(() => ultraEnableImpl(...args))
  }

  function ultraDisable(byUser = false) {
    return serializeTransition(() => ultraDisableImpl(byUser))
  }

  // "Disable" while the automatic mode sees the game running must hold until that game closes, otherwise the next
  // loop tick turns Ultra right back on.
  let autoHold = false

  async function ultraEnableImpl(manual = false, overrides = null) {

    if (process.platform !== 'win32') throw new Error('Only supported on Windows')
    normalizeConfig()
    const tweaks = normalizeTweaks(overrides?.tweaks ?? config.tweaks)
    const request = JSON.stringify([String(config.gameExePath ?? '').trim().toLowerCase(), tweaks])
    if (state.ultraEnabled) {
      if (!manual || state.request === request) {
        await applyPendingPriority(manual)
        return { ok: true, status: state, applied: state.lastApplied }
      }
      // a different selection was asked for: go back to the original system first, then apply the new one
      await ultraDisableImpl()
    } else if (Object.keys(state.undo).length) {
      await retryRestore()
    }

    state.lastError = null
    const leftover = state.undo
    state.game = null

    const game = await findGameProcess()
    if (game) state.game = game

    const exePath = game?.path || String(config.gameExePath || '').trim()
    if (!exePath) throw new Error('Selecione o executável do jogo')
    try {
      await fs.access(exePath)
    } catch (e) {
      throw new Error('Executável inválido ou inacessível')
    }

    const applied = {}
    state.undo = { ...leftover }

    /** Applies one tweak; `fn` returns its undo data and may report verified: false. */
    const step = async (key, undoKey, fn) => {
      if (!tweaks[key]) { applied[key] = { status: 'skipped' }; return }
      // its original value is still waiting to be restored: applying again would record the tweaked value as original
      if (leftover[undoKey]) { applied[key] = { status: 'failed', error: 'previous-restore-pending' }; return }
      try {
        const undo = await fn()
        state.undo[undoKey] = undo
        applied[key] = undo?.limited ? { status: 'limited', error: undo.limited } : { status: undo?.verified === false ? 'unverified' : 'ok' }
      } catch (e) {
        applied[key] = { status: 'failed', error: String(e?.message ?? e) }
      }
    }

    await step('powerPlanHigh', 'powerPlan', setPowerPlanHighPerformance)
    await step('timerResolution05', 'timerResolution', async () => {
      await startTimerResolution05ms()
      return { enabled: true, ...(await globalTimerRequestsOn() ? {} : { limited: 'timer-own-process' }) }
    })
    await step('disableFullscreenOptimizations', 'fullscreen', async () => ({ ...(await setDisableFullscreenOptimizations(exePath)), exePath }))
    await step('disableMouseAcceleration', 'mouseAccel', setMouseAccelerationDisabled)
    await step('gpuHighPerformance', 'gpuPref', async () => ({ ...(await setGpuHighPerformancePreference(exePath)), exePath }))
    await step('qosForExe', 'qos', () => setQosForExe(exePath))
    await step('disableNagle', 'nagle', setNagleDisabledOnActiveInterface)
    await step('dnsCloudflare', 'dns', applyDnsCloudflareWithUndo)
    await step('tcpStack', 'tcpStack', optimizeGlobalTcpStack)
    await step('killBackground', 'bg', killBackgroundProcesses)

    state.priorityRequested = tweaks.processPriorityHigh
    priorityFailedPid = null
    if (!tweaks.processPriorityHigh) applied.processPriorityHigh = { status: 'skipped' }
    else if (!game?.pid) applied.processPriorityHigh = { status: 'skipped', error: 'waiting-for-game' }
    else {
      try {
        await boostGame(game)
        applied.processPriorityHigh = { status: 'ok' }
      } catch (e) {
        priorityFailedPid = game.pid
        applied.processPriorityHigh = { status: 'failed', error: String(e?.message ?? e) }
      }
    }

    state.ultraEnabled = true
    state.request = request
    // turned on by hand before the game opened: the automatic mode must not turn it off for "no game running"
    state.manual = manual
    state.gameSeen = Boolean(game)
    if (manual) autoHold = false
    state.appliedAt = now()
    state.undoExePath = exePath
    config.enabled = true
    state.lastApplied = applied
    // on disk too: if DarkHub quits/crashes/updates while Ultra is on, the next start reverts these
    await writeUndoRecord(undoPath, persistableUndo(state.undo, { exePath })).catch(() => {})
    await saveConfig().catch(() => {})
    syncLoops()
    return { ok: true, status: state, applied }
  }

  /**
   * Reverts the system-wide tweaks of an undo record (in RAM, or the one left on disk by a previous run).
   * Returns what could not be reverted, so the original values are kept for another try.
   */
  async function restoreUndo(undo, exePath) {
    const u = undo && typeof undo === 'object' ? undo : {}
    const done = (v) => v && typeof v === 'object' && !v.error
    const failed = []
    const remaining = {}
    const step = async (undoKey, wanted, fn) => {
      if (!wanted) return
      try {
        await fn()
      } catch (e) {
        failed.push({ key: undoKey, error: String(e?.message ?? e) })
        remaining[undoKey] = u[undoKey]
      }
    }

    await step('powerPlan', done(u.powerPlan), () => restorePowerPlan(u.powerPlan.prev))
    // only when FSO was actually applied: restoring "nothing" would delete a flag the user set himself
    const fsoExe = u.fullscreen?.exePath || exePath
    await step('fullscreen', fsoExe && done(u.fullscreen), () => restoreFullscreenOptimizations(fsoExe, u.fullscreen.prev))
    await step('mouseAccel', done(u.mouseAccel) && u.mouseAccel.prev, () => restoreMouseAcceleration(u.mouseAccel.prev))
    const gpuExe = u.gpuPref?.exePath || exePath
    await step('gpuPref', gpuExe && done(u.gpuPref), () => restoreGpuPreference(gpuExe, u.gpuPref.prev))
    await step('qos', u.qos?.policyName, () => removeQosPolicy(u.qos.policyName))
    await step('nagle', u.nagle?.key, () => restoreNagle(u.nagle))
    await step('dns', u.dns?.adapter, () => restoreDns(u.dns.adapter, u.dns.prev))
    await step('tcpStack', u.tcpStack?.optimized, () => restoreGlobalTcpStack(u.tcpStack.rscPrev, u.tcpStack.prev))
    return { failed, remaining }
  }

  /** Reverts `undo` and keeps (in RAM and on disk) only what failed. */
  async function restoreAndKeepFailures(undo, exePath) {
    const { failed, remaining } = await restoreUndo(undo, exePath)
    state.undo = remaining
    state.restoreFailed = failed
    await writeUndoRecord(undoPath, persistableUndo(remaining, { exePath })).catch(() => {})
    return failed
  }

  function retryRestore() {
    return restoreAndKeepFailures(state.undo, String(state.undoExePath || config.gameExePath || '').trim())
  }

  /** A previous run quit with Ultra on (crash, update, kill): put the system back before anything else starts. */
  async function revertLeftoverUndo() {
    if (process.platform !== 'win32') return
    const record = await readUndoRecord(undoPath)
    if (!record) { await clearUndoRecord(undoPath); return }
    state.undoExePath = record.exePath
    await restoreAndKeepFailures(record.undo, record.exePath)
    if (config.enabled) {
      config.enabled = false
      await saveConfig().catch(() => {})
    }
  }

  function disableResult(failed) {
    if (!failed.length) return { ok: true, status: state }
    return { ok: false, partial: true, error: 'restore-incomplete', failed, status: state }
  }

  async function ultraDisableImpl(byUser = false) {

    if (byUser && config.auto) autoHold = true
    if (!state.ultraEnabled) return Object.keys(state.undo).length ? disableResult(await retryRestore()) : { ok: true, status: state }

    try {
      await stopTimerResolution()
    } catch {}

    // the tweaks were applied to the exe found running (or the configured one) at enable time
    const failed = await retryRestore()
    try {
      await restoreGamePriority()
    } catch (e) {
      // dies with the game, so it is reported but not kept for another try
      failed.push({ key: 'processPriorityHigh', error: String(e?.message ?? e) })
    }

    state.ultraEnabled = false
    state.request = null
    state.priorityRequested = false
    state.appliedAt = null
    state.game = null
    if (!Object.keys(state.undo).length) state.undoExePath = null
    config.enabled = false
    await saveConfig().catch(() => {})
    syncLoops()
    return disableResult(failed)
  }

  // what is registered right now: `config.hotkey` may already hold the new choice when this one has to go
  let registeredHotkey = null

  function unregisterHotkey() {
    if (!registeredHotkey) return
    try {
      globalShortcut.unregister(registeredHotkey)
    } catch {}
    registeredHotkey = null
  }

  function registerHotkey() {

    unregisterHotkey()
    const hk = String(config.hotkey ?? '').trim()
    if (!hk) return { ok: true, enabled: false }
    let ok = false
    try {
      ok = globalShortcut.register(hk, async () => {
        try {
          if (state.ultraEnabled) await ultraDisable(true)
          else await ultraEnable(true)
        } catch (e) {
          state.lastError = String(e?.message ?? e)
        }
      })
    } catch {}
    if (!ok) return { ok: false, error: 'Falha ao registrar hotkey (atalho inválido ou em uso).' }
    registeredHotkey = hk
    return { ok: true, enabled: true, hotkey: hk }
  }

  const cpuLoadTracker = new CpuLoadTracker()

  async function updateMetricsFast() {
    const ts = now()
    const totalRam = os.totalmem()
    const freeRam = os.freemem()
    const cpuLoad = cpuLoadTracker.sample()
    metrics.ts = ts
    if (cpuLoad !== null) metrics.cpuPct = cpuLoad
    metrics.ramPct = totalRam ? ((totalRam - freeRam) / totalRam) * 100 : null
  }

  async function updateGpuUsage() {
    if (process.platform !== 'win32') return
    if (!config.gpuPollingEnabled) {
      metrics.gpuPct = null
      return
    }
    try {
      const { code, stdout } = await runPowerShell(PS_GPU_3D_USAGE, { timeoutMs: 12000 })
      if (code === 0) {
        const text = String(stripBom(stdout)).trim()
        const n = Number(text)
        if (!text) metrics.gpuPct = null
        else if (Number.isFinite(n)) metrics.gpuPct = Math.max(0, Math.min(100, n))
      }
    } catch {}
  }

  async function updatePing() {
    if (process.platform !== 'win32') return
    const host = String(config.pingHost ?? '1.1.1.1').trim() || '1.1.1.1'
    if (!isSafePingHost(host)) {
      metrics.pingMs = null
      state.lastError = 'Host de ping invalido'
      return
    }

    try {
      const nativeRes = await nativeLatencyClient.pingNative(host, 1200)
      if (nativeRes && typeof nativeRes.latency_ms === 'number') {
        metrics.pingMs = nativeRes.latency_ms
        return
      }
    } catch {}

    await new Promise((resolve) => {
      const start = Date.now()
      const socket = new net.Socket()
      socket.setTimeout(1000)

      const finish = (ms) => {
        socket.destroy()
        metrics.pingMs = ms
        resolve()
      }

      socket.on('connect', () => finish(Math.min(Date.now() - start, 300)))
      socket.on('timeout', () => finish(null))
      socket.on('error', () => finish(null))
      socket.connect(53, host)
    })
  }

  async function smartCleanRam(excludePid) {
    if (process.platform !== 'win32') return
    const ex = Number(excludePid)
    const exPid = Number.isFinite(ex) && ex > 0 ? Math.trunc(ex) : -1

    try {
      const cleanRes = await nativeLatencyClient.cleanRam(exPid)
      if (cleanRes && cleanRes.processes_cleaned !== undefined) return cleanRes
    } catch {}

    const ps = `
      $ErrorActionPreference='SilentlyContinue'
      Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class Psapi {
  [DllImport("psapi.dll")] public static extern int EmptyWorkingSet(IntPtr hProcess);
}
"@
      $excludePid = ${exPid}
      $critical = @('System','Idle','Registry','smss','csrss','wininit','winlogon','services','lsass','dwm','audiodg')
      Get-Process | Where-Object {
        $_.Id -ne $excludePid -and
        $_.ProcessName -notin $critical -and
        $_.WorkingSet64 -ge 300MB
      } | ForEach-Object {
        try { [Psapi]::EmptyWorkingSet($_.Handle) | Out-Null } catch {}
      }
    `
    await runPowerShell(ps, { timeoutMs: 45000 })
  }

  let loopBusy = false
  async function loop() {
    // ultraEnable can take far longer than the 1.5 s tick; don't stack ticks.
    if (loopBusy) return
    loopBusy = true
    try {
      await loopTick()
    } finally {
      loopBusy = false
    }
  }

  async function loopTick() {
    try {
      await updateMetricsFast()
    } catch {}

    if (config.auto && !state.ultraEnabled) {
      try {
        const game = await findGameProcess()
        if (!game) autoHold = false
        else if (!autoHold) await ultraEnable(false)
      } catch (e) {
        state.lastError = String(e?.message ?? e)
      }
    } else if (config.auto && state.ultraEnabled) {
      try {
        const game = await findGameProcess()
        if (game) state.gameSeen = true
        else if (!state.manual || state.gameSeen) await ultraDisable()
      } catch {}
    }

    if (state.ultraEnabled && state.priorityRequested) {
      await serializeTransition(() => applyPendingPriority()).catch(() => {})
    }

    // nobody is reading the metrics any more and no feature needs the loop: go idle
    syncLoops()
  }

  // The loops only run while something needs them, not 24/7:
  //  - the 1.5 s loop (CPU/RAM metrics + auto mode's game detection): auto mode on, Ultra on, or metrics wanted;
  //  - the 5 s ping and the 15 s GPU counter (a PowerShell Get-Counter each time): only while metrics are wanted.
  // "Metrics wanted" = the page or the widget polled latency:getConfig in the last METRICS_IDLE_MS (the renderer
  // stops polling when the window is hidden, so a DarkHub sitting in the tray goes fully idle).
  const METRICS_IDLE_MS = 10000
  let loopsActive = false
  let lastMetricsDemand = 0

  function syncLoops() {
    const demand = loopsActive && now() - lastMetricsDemand < METRICS_IDLE_MS
    const wantLoop = loopsActive && (demand || config.auto || state.ultraEnabled)
    if (wantLoop && !timers.loop) timers.loop = setInterval(loop, 1500)
    if (!wantLoop && timers.loop) { clearInterval(timers.loop); timers.loop = null }

    if (demand && !timers.ping) {
      updatePing().catch(() => {})
      timers.ping = setInterval(() => updatePing().catch(() => {}), 5000)
    }
    if (!demand && timers.ping) { clearInterval(timers.ping); timers.ping = null }

    const wantGpu = demand && config.gpuPollingEnabled
    if (wantGpu && !timers.gpu) {
      updateGpuUsage().catch(() => {})
      timers.gpu = setInterval(() => updateGpuUsage().catch(() => {}), 15000)
    }
    if (!wantGpu && timers.gpu) { clearInterval(timers.gpu); timers.gpu = null }
    if (!wantGpu) metrics.gpuPct = null
  }

  /** Smart Clean is its own opt-in feature (every N minutes): it runs on its own timer whenever configured. */
  function syncSmartClean(force = false) {
    const minutes = loopsActive ? clampInt(config.smartCleanMinutes, 0, 240, 0) : 0
    if (minutes <= 0) {
      if (timers.smartClean) clearInterval(timers.smartClean)
      timers.smartClean = null
      return
    }
    if (timers.smartClean && !force) return
    if (timers.smartClean) clearInterval(timers.smartClean)
    timers.smartClean = setInterval(() => {
      if (state.ultraEnabled && !config.smartCleanDuringGaming) return
      smartCleanRam(state.game?.pid).catch(() => {})
    }, clampInt(config.smartCleanMinutes, 1, 240, 10) * 60_000)
  }

  function start() {
    if (loopsActive) return
    loopsActive = true
    syncSmartClean()
    syncLoops()
  }

  async function stop() {
    try {
      if (state.ultraEnabled) await ultraDisable()
    } catch {}
    loopsActive = false
    for (const k of Object.keys(timers)) {
      const t = timers[k]
      if (t) clearInterval(t)
      timers[k] = null
    }
    unregisterHotkey()
    await stopTimerResolution().catch(() => {})
    try { nativeLatencyClient.dispose() } catch {}
  }

  ipcMain.handle('latency:getConfig', async () => {
    // someone is looking at the metrics: keep (or start) the loops that refresh them
    lastMetricsDemand = now()
    if (loopsActive && !timers.loop) updateMetricsFast().catch(() => {})
    syncLoops()
    // Polled every 1.5 s by the page and the global GuardianWidget: don't spawn
    // the native daemon just to read the timer; only ask it when it is alive.
    let timerRes = null
    if (nativeLatencyClient.process) {
      try {
        timerRes = await nativeLatencyClient.queryTimer()
      } catch {}
    }
    return { ok: true, config, status: { ...state, timerResolutionInfo: timerRes || state.timerResolutionInfo }, metrics }
  })

  ipcMain.handle('latency:queryTimer', async () => {
    try {
      const res = await nativeLatencyClient.queryTimer()
      return { ok: true, data: res }
    } catch (e) {
      return { ok: false, error: String(e?.message ?? e) }
    }
  })

  ipcMain.handle('latency:getCpuTopology', async () => {
    try {
      const res = await nativeLatencyClient.getCpuTopology()
      return { ok: true, data: res }
    } catch (e) {
      return { ok: false, error: String(e?.message ?? e) }
    }
  })

  ipcMain.handle('latency:setConfig', async (_event, payload) => {
    const prevSmart = clampInt(config.smartCleanMinutes, 0, 240, 0)
    config = {
      ...config,
      ...(payload && typeof payload === 'object' ? payload : {})
    }
    normalizeConfig()
    const res = registerHotkey()

    syncSmartClean(clampInt(config.smartCleanMinutes, 0, 240, 0) !== prevSmart)
    syncLoops()
    await saveConfig().catch(() => {})
    return { ok: true, config, hotkey: res }
  })

  ipcMain.handle('latency:enableUltra', async () => {
    try {
      const res = await ultraEnable(true)
      return res
    } catch (e) {
      state.lastError = String(e?.message ?? e)
      return { ok: false, error: state.lastError }
    }
  })

  ipcMain.handle('latency:enableUltraStable', async (_event, payload) => {
    try {
      if (process.platform !== 'win32') return { ok: false, error: 'Only supported on Windows' }
      if (payload && typeof payload === 'object') {
        if (typeof payload.gameExePath === 'string') config.gameExePath = payload.gameExePath
        if (typeof payload.hotkey === 'string') config.hotkey = payload.hotkey
        if (typeof payload.auto === 'boolean') config.auto = payload.auto
        if (typeof payload.pingHost === 'string') config.pingHost = payload.pingHost
        if (typeof payload.overlayEnabled === 'boolean') config.overlayEnabled = payload.overlayEnabled
        if (typeof payload.shieldEnabled === 'boolean') config.shieldEnabled = payload.shieldEnabled
        if (payload.shieldDeltaMs != null) config.shieldDeltaMs = payload.shieldDeltaMs
        if (payload.shieldMinMs != null) config.shieldMinMs = payload.shieldMinMs
        if (typeof payload.shieldBeep === 'boolean') config.shieldBeep = payload.shieldBeep
      }
      normalizeConfig()
      await saveConfig().catch(() => {})
      const hotkey = registerHotkey()
      return { ...(await ultraEnable(true, { tweaks: DEFAULT_TWEAKS })), hotkey }
    } catch (e) {
      state.lastError = String(e?.message ?? e)
      return { ok: false, error: state.lastError }
    }
  })

  ipcMain.handle('latency:disableUltra', async () => {
    try {
      return await ultraDisable(true)
    } catch (e) {
      state.lastError = String(e?.message ?? e)
      return { ok: false, error: state.lastError }
    }
  })

  ipcMain.handle('latency:toggleUltra', async () => {
    try {
      if (state.ultraEnabled) return await ultraDisable(true)
      return await ultraEnable(true)
    } catch (e) {
      state.lastError = String(e?.message ?? e)
      return { ok: false, error: state.lastError }
    }
  })

  ipcMain.handle('latency:boostNow', async () => {
    try {
      if (process.platform !== 'win32') return { ok: false, error: 'Only supported on Windows' }
      // report only what really happened (both steps used to be claimed even when they failed)
      const dns = await runCommand('ipconfig', ['/flushdns'], { timeoutMs: 8000 }).then((r) => r?.code === 0, () => false)
      const parts = [dns ? 'cache de DNS limpo' : 'falha ao limpar o cache de DNS']
      let ramOk = null
      if (!state.game?.pid) {
        const r = await smartCleanRam(null).catch(() => null)
        ramOk = Boolean(r && r.processes_cleaned !== undefined)
        parts.push(ramOk ? `Smart Clean em ${r.processes_cleaned} processo(s)` : 'Smart Clean nao executou')
      } else parts.push('Smart Clean pulado durante o jogo')
      const ok = dns && ramOk !== false
      return ok ? { ok: true, msg: `BOOST NOW: ${parts.join('; ')}.` } : { ok: false, error: `BOOST NOW incompleto: ${parts.join('; ')}.` }
    } catch (e) {
      return { ok: false, error: String(e?.message ?? e) }
    }
  })

  ipcMain.handle('latency:launchGameWithProfile', async (_event, payload) => {
    if (process.platform !== 'win32') return { ok: false, error: 'Only supported on Windows' }
    const launch = parseLaunchPayload(payload)
    const { exePath, args, workingDir } = launch
    if (!exePath) return { ok: false, error: 'exePath inválido' }
    const profile = payload?.profile && typeof payload.profile === 'object' ? payload.profile : {}

    if (launchedGame?.proc) {
      return { ok: false, error: 'Já existe um jogo lançado pelo DarkHub rodando.' }
    }

    const prevConfig = { ...config }
    const prevUltra = Boolean(state.ultraEnabled)

    config.gameExePath = exePath
    config.auto = false
    if (typeof profile.pingHost === 'string' && profile.pingHost.trim()) config.pingHost = profile.pingHost.trim()
    if (typeof profile.overlayEnabled === 'boolean') config.overlayEnabled = profile.overlayEnabled
    if (typeof profile.shieldEnabled === 'boolean') config.shieldEnabled = profile.shieldEnabled
    if (profile.shieldDeltaMs != null) config.shieldDeltaMs = clampInt(profile.shieldDeltaMs, 5, 300, 30)
    if (profile.shieldMinMs != null) config.shieldMinMs = clampInt(profile.shieldMinMs, 10, 500, 80)
    if (typeof profile.shieldBeep === 'boolean') config.shieldBeep = profile.shieldBeep
    if (profile.smartCleanMinutes != null) config.smartCleanMinutes = clampInt(profile.smartCleanMinutes, 0, 240, 10)
    if (typeof profile.smartCleanDuringGaming === 'boolean') config.smartCleanDuringGaming = profile.smartCleanDuringGaming
    if (typeof profile.gpuPollingEnabled === 'boolean') config.gpuPollingEnabled = profile.gpuPollingEnabled
    if (profile.tweaks && typeof profile.tweaks === 'object') config.tweaks = { ...profile.tweaks }
    normalizeConfig()

    try {
      await saveConfig().catch(() => {})
      registerHotkey()

      let exited = false
      const proc = await launchTrackedGame({ app, getLibraryStore, broadcast: broadcastEvent }, launch, async () => {
        exited = true
        launchedGame = null
        try {
          // serialized after an enable that may still be running, so a game that closes early never leaves it on
          if (profile.enableUltraOnLaunch) await ultraDisable()
        } catch {}
        try {
          config = prevConfig
          await saveConfig().catch(() => {})
          registerHotkey()
          syncLoops() // the restored config may have auto mode on again
          if (prevUltra && !state.ultraEnabled) {
            try {
              await ultraEnable(true)
            } catch {}
          }
        } catch {}
      })
      // a launcher stub may already have exited: do not leave it marked as running
      if (!exited) launchedGame = { proc }

      // Per-process tweaks (priority etc.) need the game running: launchers start it a few seconds later,
      // so wait up to 15 s for the process before applying, and report what was applied.
      let applied = null
      let applyError = null
      if (profile.enableUltraOnLaunch) {
        for (let i = 0; i < 15 && !(await findGameProcess()) && proc.exitCode === null && !exited; i++) {
          await new Promise((r) => setTimeout(r, 1000))
          processSnapshotCache = { ts: 0, list: [] }
        }
        // the exit handler undoes the tweaks: if the game already closed, there is nothing to apply
        if (proc.exitCode === null && !exited) {
          try {
            applied = (await ultraEnable(true))?.applied ?? state.lastApplied ?? null
          } catch (e) {
            applyError = state.lastError = String(e?.message ?? e)
          }
        }
      }

      return { ok: true, pid: proc.pid, exePath, args, workingDir, applied, applyError }
    } catch (e) {
      config = prevConfig
      await saveConfig().catch(() => {})
      registerHotkey()
      syncLoops()
      return { ok: false, error: String(e?.message ?? e) }
    }
  })

  loadConfig()
    .then(async () => {
      normalizeConfig()
      // queued with the Ultra transitions: enabling it meanwhile must not have its undo data overwritten
      await serializeTransition(() => revertLeftoverUndo()).catch(() => {})
      registerHotkey()
      start()
    })
    .catch(() => {
      normalizeConfig()
      start()
    })

  return {
    stop
  }
}
