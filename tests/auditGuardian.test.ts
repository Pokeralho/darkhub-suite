// @vitest-environment node
// Audit 0.10: Ultra Low Latency. Everything that touches Windows is faked; nothing here changes the PC.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'

const h = vi.hoisted(() => ({
  shortcuts: new Map<string, () => void>(),
  elevated: vi.fn(),
  boost: vi.fn(),
  setPriority: vi.fn()
}))
vi.mock('electron', () => ({
  app: { getPath: () => '' },
  globalShortcut: {
    register: (k: string, fn: () => void) => { if (k === 'TAKEN') return false; h.shortcuts.set(k, fn); return true },
    unregister: (k: string) => { h.shortcuts.delete(k) }
  }
}))
vi.mock('../electron/services/optimizer/ElevationHelper.js', () => ({ default: { runElevatedPowerShell: h.elevated } }))
vi.mock('../electron/services/NativeLatencyClient.js', () => ({
  default: {
    process: null, boostProcess: h.boost, setPriority: h.setPriority, dispose: () => {},
    lockTimer: async () => ({ locked: true }), unlockTimer: async () => {}, pingNative: async () => ({ latency_ms: 1 }), cleanRam: async () => null
  }
}))

// @ts-ignore plain JS module
const { registerLatencyGuardian, DEFAULT_TWEAKS, PS_GPU_3D_USAGE } = await import('../electron/latencyGuardian.js')
// @ts-ignore plain JS module
const { parseNetshTcpGlobal } = await import('../electron/services/latencyUndoStore.js')

const HIGH = '8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c'
const BALANCED = '381b4222-f694-41f0-9685-ff5bb260df2e'
const NONE = Object.fromEntries(Object.keys(DEFAULT_TWEAKS).map((k) => [k, false]))
const netsh = (v: Record<string, string> = {}) => [
  'Consultando estado ativo...', '', 'Parâmetros TCP Globais', '----------------------------------------------',
  `Estado de Dimensionamento no Lado de Recepção          : ${v.rss ?? 'enabled'}`,
  'Nível de Ajuste Automático da Janela de Recebimento    : normal',
  'Provedor de Controle de Congestão de Complementos      : default',
  `Funcionalidade ECN                                     : ${v.ecn ?? 'disabled'}`,
  `Carimbos de Data/Hora RFC 1323                         : ${v.ts ?? 'allowed'}`,
  'RTO Inicial                                            : 1000',
  `Estado de União do Segmento de Recepção                : ${v.rsc ?? 'enabled'}`,
  'Resiliência Rtt Não Sack                               : disabled',
  `Máximo de Retransmissões SYN                           : ${v.syn ?? '4'}`,
  `Fast Open                                              : ${v.fo ?? 'disabled'}`,
  'Fast Open Fallback                                     : enabled', 'HyStart                                                : enabled',
  'Redução de Taxa Proporcional                           : enabled', 'Perfil de Ritmo                                        : off'
].join('\r\n')

let dir = ''
let exe = ''
let stop: undefined | (() => Promise<void>)
let world: { plan: string; personality: number; tcp: Record<string, string>; procs: any[]; psFail: RegExp | null; ps: string[]; cmds: string[] }

async function guardian(config: any = {}) {
  fs.writeFileSync(path.join(dir, 'latency.json'), JSON.stringify({ gameExePath: exe, tweaks: NONE, hotkey: 'Ctrl+F1', ...config }))
  const handlers: Record<string, (e: unknown, p?: any) => Promise<any>> = {}
  stop = registerLatencyGuardian({
    app: { getPath: () => dir },
    ipcMain: { handle: (c: string, fn: any) => { handlers[c] = fn } },
    si: { processes: async () => ({ list: world.procs }) },
    runCommand: async (cmd: string, args: string[]) => {
      world.cmds.push(`${cmd} ${args.join(' ')}`)
      const ok = (stdout = '') => ({ code: 0, stdout, stderr: '' })
      if (args[0] === '/getactivescheme') return ok(`GUID: ${world.plan} (x)`)
      if (args[0] === '/qh') return ok(`min 0x00000000\nAC 0x0000000${world.personality}\nDC 0x00000002`)
      if (args[0] === '/setactive') {
        if (world.psFail?.test('powerplan')) return { code: 1, stdout: '', stderr: 'recusado' }
        world.plan = args[1] === 'SCHEME_MIN' ? HIGH : args[1]
        return ok()
      }
      if (args[0] === '/list') return ok(`${HIGH}\n${BALANCED}`)
      if (cmd === 'netsh') return ok(netsh(world.tcp))
      return ok()
    },
    runPowerShell: async (s: string) => { world.ps.push(s); return { code: 0, stdout: '', stderr: '' } },
    stripBom: (s: string) => s,
    getActiveAdapterName: async () => 'Ethernet',
    BrowserWindow: { getAllWindows: () => [] }
  }).stop
  await vi.waitFor(() => expect(h.shortcuts.size).toBe(1))
  return (c: string, p?: any) => handlers[`latency:${c}`]({}, p)
}

beforeEach(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dh-guardian-'))
  exe = path.join(dir, 'game.exe')
  fs.writeFileSync(exe, 'MZ')
  world = { plan: BALANCED, personality: 2, tcp: {}, procs: [], psFail: null, ps: [], cmds: [] }
  h.shortcuts.clear()
  h.boost.mockReset().mockResolvedValue({ priority_ok: true, prev_priority: 'normal' })
  h.setPriority.mockReset().mockResolvedValue(true)
  h.elevated.mockReset().mockImplementation(async (s: string) => {
    for (const [, k, v] of s.matchAll(/tcp set global (\w+)=(\w+)/g)) {
      const key = ({ timestamps: 'ts', ecncapability: 'ecn', rsc: 'rsc', rss: 'rss', maxsynretransmissions: 'syn', fastopen: 'fo' } as any)[k]
      world.tcp[key] = v
    }
    return { code: 0, stdout: '', stderr: '' }
  })
})
afterEach(async () => { vi.useRealTimers(); world.psFail = null; await stop?.(); stop = undefined; fs.rmSync(dir, { recursive: true, force: true }) })

const game = () => ({ pid: process.pid, name: 'game.exe', path: exe })

describe('Ultra Low Latency', () => {
  it('the stable preset leaves the TCP stack alone', async () => {
    expect(DEFAULT_TWEAKS.tcpStack).toBe(false)
    const call = await guardian({ tweaks: { ...NONE, tcpStack: undefined } })
    const r = await call('enableUltra')
    expect(r.applied.tcpStack.status).toBe('skipped')
    expect(h.elevated).not.toHaveBeenCalled()
  })

  it('TCP stack goes back to the values netsh showed before', async () => {
    const before = { ts: 'allowed', ecn: 'enabled', rsc: 'enabled', rss: 'disabled', syn: '3', fo: 'disabled' }
    world.tcp = { ...before }
    const call = await guardian({ tweaks: { ...NONE, tcpStack: true } })
    expect((await call('enableUltra')).applied.tcpStack.status).toBe('ok')
    expect(world.tcp).toMatchObject({ ts: 'disabled', rsc: 'disabled', syn: '2' })
    expect((await call('disableUltra')).ok).toBe(true)
    expect(world.tcp).toEqual(before)
  })

  it('reports a restore that failed and keeps the original for another try', async () => {
    const call = await guardian({ tweaks: { ...NONE, powerPlanHigh: true } })
    expect((await call('enableUltra')).applied.powerPlanHigh.status).toBe('ok')
    world.psFail = /powerplan/
    const r = await call('disableUltra')
    expect(r).toMatchObject({ ok: false, error: 'restore-incomplete' })
    expect(r.failed[0].key).toBe('powerPlan')
    expect(fs.readFileSync(path.join(dir, 'latency-undo.json'), 'utf8')).toContain(BALANCED)
    world.psFail = null
    expect((await call('disableUltra')).ok).toBe(true)
    expect(world.plan).toBe(BALANCED)
    expect(fs.existsSync(path.join(dir, 'latency-undo.json'))).toBe(false)
  })

  it('keeps a plan that is already in the high performance family', async () => {
    world.plan = '3f0c4c5e-6d8b-4a3a-9f2e-0da7c0de0001'
    world.personality = 1
    const call = await guardian({ tweaks: { ...NONE, powerPlanHigh: true } })
    await call('enableUltra')
    await call('disableUltra')
    expect(world.cmds.some((c) => c.includes('/setactive'))).toBe(false)
  })

  it('raises the game that opens after Ultra, and gives its priority back', async () => {
    const call = await guardian({ tweaks: { ...NONE, processPriorityHigh: true } })
    expect((await call('enableUltra')).applied.processPriorityHigh).toEqual({ status: 'skipped', error: 'waiting-for-game' })
    expect(h.boost).not.toHaveBeenCalled()
    world.procs = [game()]
    h.boost.mockResolvedValue({ priority_ok: true, prev_priority: 'above_normal' })
    await vi.waitFor(() => expect(h.boost).toHaveBeenCalledWith(process.pid, { priority: 'high' }), { timeout: 9000, interval: 100 })
    await call('disableUltra')
    expect(h.setPriority).toHaveBeenCalledWith(process.pid, 'above_normal')
  }, 12000)

  it('changing the hotkey releases the old one', async () => {
    const call = await guardian()
    expect([...h.shortcuts.keys()]).toEqual(['Ctrl+F1'])
    await call('setConfig', { hotkey: 'Ctrl+F2' })
    expect([...h.shortcuts.keys()]).toEqual(['Ctrl+F2'])
    expect((await call('setConfig', { hotkey: 'TAKEN' })).hotkey.ok).toBe(false)
    expect(h.shortcuts.size).toBe(0)
  })

  it('enabling by hand keeps the automatic mode on', async () => {
    const call = await guardian({ auto: true })
    await call('enableUltra')
    expect((await call('getConfig')).config.auto).toBe(true)
    // no game yet: the automatic mode must not turn off what the person just turned on
    await new Promise((r) => setTimeout(r, 1800))
    expect((await call('getConfig')).status.ultraEnabled).toBe(true)
  })

  it('says that the 0.5 ms timer does not reach the game', async () => {
    const call = await guardian({ tweaks: { ...NONE, timerResolution05: true } })
    expect((await call('enableUltra')).applied.timerResolution05).toEqual({ status: 'limited', error: 'timer-own-process' })
  })

  it('applies the mouse change to the running session', async () => {
    const call = await guardian({ tweaks: { ...NONE, disableMouseAcceleration: true } })
    await call('enableUltra')
    expect(world.ps.join('\n')).toMatch(/SystemParametersInfo/)
  })
})

describe('parsers', () => {
  it('reads netsh in any Windows language', () => {
    expect(parseNetshTcpGlobal(netsh())).toEqual({ rss: 'enabled', ecn: 'disabled', timestamps: 'allowed', rsc: 'enabled', maxSyn: 4, fastopen: 'disabled' })
    expect(parseNetshTcpGlobal('nothing useful')).toBeNull()
  })

  it('asks for a counter path Windows accepts', () => {
    expect(PS_GPU_3D_USAGE).toContain("'\\GPU Engine(*engtype_3D)\\Utilization Percentage'")
  })
})
