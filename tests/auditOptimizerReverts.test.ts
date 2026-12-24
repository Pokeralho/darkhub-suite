// @vitest-environment node
// Audit 0.10: reverts that reported success without changing anything, status read from markers only, and network
// values lost when another adapter was active.
import { beforeEach, describe, expect, it, vi } from 'vitest'
import os from 'node:os'

const h = vi.hoisted(() => ({
  ps: vi.fn(), cmd: vi.fn(), marked: vi.fn()
}))
vi.mock('electron', () => ({ app: { getPath: () => os.tmpdir(), isPackaged: false } }))
vi.mock('../electron/services/PowerShellRunner.js', async (orig) => ({ ...(await orig() as object), runPowerShell: h.ps, runCommand: h.cmd, runPowerShellJson: vi.fn(async () => null) }))
vi.mock('../electron/services/optimizer/ElevationHelper.js', () => ({
  default: { runMarked: h.marked, isElevated: async () => false, runElevatedPowerShell: vi.fn(async () => { throw new Error('elevation is not allowed in tests') }) }
}))
vi.mock('../electron/services/optimizer/SysOps.js', () => ({
  default: { available: () => false, readRegistry: async () => null, writeRegistry: async () => null }
}))

// @ts-ignore plain JS module
const engine = (await import('../electron/services/optimizer/DeepTweaksEngine.js')).default as any
// @ts-ignore plain JS module
const { regEntryId } = await import('../electron/services/optimizer/OptimizerUtils.js')
// @ts-ignore plain JS module
const network = (await import('../electron/services/optimizer/NetworkEngine.js')).default as any
// @ts-ignore plain JS module
const system = (await import('../electron/services/optimizer/SystemEngine.js')).default as any

/** In-memory registry behind the engine's two primitives. */
const reg = new Map<string, { type: string; value: string }>()
const goneKeys = new Set<string>()
engine.readEntries = async (entries: any[]) => new Map(entries.map((e) => {
  const id = regEntryId(e.key, e.name)
  const v = reg.get(id)
  return [id, { exists: !!v, keyExists: !goneKeys.has(e.key), type: v?.type, value: v?.value }]
}))
engine.runRegistryOps = async (ops: any[], cmds: any[] = []) => {
  const out: any = ops.map((op) => {
    const id = regEntryId(op.key, op.name || '')
    if (op.deleteValue) reg.delete(id)
    else if (!op.deleteKey && !op.deleteKeyIfEmpty) reg.set(id, { type: op.type, value: String(op.data) })
    return { ok: true }
  })
  out.cmdResults = new Map(cmds.map((c) => [c.di, { ok: true }]))
  out.stdout = ''
  return out
}
engine.ensureResolved = async () => {}
engine.saveUndoStore = () => {}
engine.runLiveAction = async () => true
engine.restartExplorer = async () => true

const TIMER = 'tweak:globalTimer'
const KERNEL = 'HKLM\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\kernel'
const iface = (g: string) => `HKLM\\SYSTEM\\CurrentControlSet\\Services\\Tcpip\\Parameters\\Interfaces\\${g}`
const value = (key: string, name: string) => reg.get(regEntryId(key, name))?.value

beforeEach(() => {
  reg.clear(); goneKeys.clear(); engine.deepTweaksUndoStore.clear()
  h.ps.mockReset().mockResolvedValue({ code: 0, stdout: '', stderr: '' })
  h.cmd.mockReset().mockResolvedValue({ code: 0, stdout: '', stderr: '' })
  h.marked.mockReset().mockResolvedValue({ ok: true, out: '' })
})

describe('tweaks', () => {
  it('global timer: writes the documented value, needs a restart and goes back to absent', async () => {
    const r = await engine.applyTweaks([TIMER])
    expect(r.ok).toBe(true)
    expect(r.needsReboot).toBe(true)
    expect(value(KERNEL, 'GlobalTimerResolutionRequests')).toBe('1')
    expect((await engine.revertTweaks([TIMER])).ok).toBe(true)
    expect(value(KERNEL, 'GlobalTimerResolutionRequests')).toBeUndefined()
  })

  it('the first revert of a tweak that was already active really turns it off', async () => {
    reg.set(regEntryId(KERNEL, 'GlobalTimerResolutionRequests'), { type: 'REG_DWORD', value: '1' })
    await engine.applyTweaks([TIMER])
    expect((await engine.revertTweaks([TIMER])).ok).toBe(true)
    expect(value(KERNEL, 'GlobalTimerResolutionRequests')).toBeUndefined()
  })

  it('undo and composite reverts still go back to exactly what was there', async () => {
    const id = regEntryId(KERNEL, 'GlobalTimerResolutionRequests')
    for (const back of [() => engine.undoTweaks([TIMER]), () => engine.revertTweaks([TIMER], undefined, { exact: true })]) {
      reg.set(id, { type: 'REG_DWORD', value: '1' })
      await engine.applyTweaks([TIMER])
      expect((await back()).ok).toBe(true)
      expect(reg.get(id)?.value).toBe('1')
    }
  })

  it('telemetry tasks are not "active" once Windows turned one back on', async () => {
    reg.set(regEntryId('HKLM\\SOFTWARE\\DarkHub\\Tweaks', 'TelemetryTasks'), { type: 'REG_DWORD', value: '1' })
    h.ps.mockResolvedValue({ code: 0, stdout: '1', stderr: '' })
    expect((await engine.checkTweaksStatus()).status['tweak:disableTelemetryTasks']).toBe(true)
    h.ps.mockResolvedValue({ code: 0, stdout: '0', stderr: '' })
    const s = await engine.checkTweaksStatus()
    expect(s.status['tweak:disableTelemetryTasks']).toBe(false)
    expect(s.partial['tweak:disableTelemetryTasks']).toBe(true)
    h.ps.mockResolvedValue({ code: 1, stdout: '', stderr: 'x' }) // unreadable: keep the marker
    expect((await engine.checkTweaksStatus()).status['tweak:disableTelemetryTasks']).toBe(true)
  })
})

describe('advanced network', () => {
  const A = { name: 'Ethernet', guid: '{AAAAAAAA-0000-0000-0000-000000000001}' }
  const B = { name: 'Wi-Fi', guid: '{BBBBBBBB-0000-0000-0000-000000000002}' }
  const eee = (list: any[]) => h.ps.mockResolvedValue({ code: 0, stdout: JSON.stringify(list), stderr: '' })

  it('restores every adapter it ever touched, not only the last one', async () => {
    reg.set(regEntryId(iface(A.guid), 'TcpAckFrequency'), { type: 'REG_DWORD', value: '2' })
    network.getUpAdapters = async () => [A]
    eee([{ name: A.name, value: '1' }])
    expect((await network.advancedNetworkApply()).ok).toBe(true)
    network.getUpAdapters = async () => [B]
    eee([{ name: B.name, value: '2' }])
    expect((await network.advancedNetworkApply()).ok).toBe(true)
    expect(JSON.stringify([...engine.deepTweaksUndoStore.values()])).toMatch(/"name":"Ethernet","value":"1".*"name":"Wi-Fi","value":"2"/)

    expect((await network.advancedNetworkRevert()).ok).toBe(true)
    expect(value(iface(A.guid), 'TcpAckFrequency')).toBe('2')
    expect(value(iface(A.guid), 'TCPNoDelay')).toBeUndefined()
    expect(value(iface(B.guid), 'TcpAckFrequency')).toBeUndefined()
    expect(value(iface(B.guid), 'TCPNoDelay')).toBeUndefined()
  })

  it('an adapter that no longer exists does not make the tweak look off', async () => {
    eee([])
    network.getUpAdapters = async () => [A]
    await network.advancedNetworkApply()
    network.getUpAdapters = async () => [B]
    await network.advancedNetworkApply()
    for (const n of ['TcpAckFrequency', 'TCPNoDelay']) reg.delete(regEntryId(iface(A.guid), n))
    goneKeys.add(iface(A.guid))
    expect((await engine.checkTweaksStatus()).status['network:advanced']).toBe(true)
  })
})

describe('core parking', () => {
  const P1 = '381b4222-f694-41f0-9685-ff5bb260df2e'
  const P2 = '8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c'
  const out = (scheme: string, min: string) => ({ ok: true, out: `DHSNAP|scheme|${scheme}\nDHSNAP|CPMINCORES|${min}\nDHSNAP|CPMAXCORES|100\nDHAFT|CPMINCORES|100\nDHAFT|CPMAXCORES|100` })

  it('reads the hidden setting and keeps one snapshot per plan', async () => {
    h.marked.mockResolvedValue(out(P1, '10'))
    expect((await system.applyCpuUnpark()).ok).toBe(true)
    expect(h.marked.mock.calls[0][0]).toMatch(/powercfg\.exe \/qh \$scheme SUB_PROCESSOR/)
    expect(h.marked.mock.calls[0][0]).not.toMatch(/\/query/)
    h.marked.mockResolvedValue(out(P2, '50'))
    await system.applyCpuUnpark()
    h.marked.mockResolvedValue({ ok: true, out: '' })
    expect((await system.revertCpuUnpark()).ok).toBe(true)
    const script = h.marked.mock.calls[2][0]
    expect(script).toContain(`DhSetAc '${P1}' 'CPMINCORES' 10`)
    expect(script).toContain(`DhSetAc '${P2}' 'CPMINCORES' 50`)
  })

  it('goes back through powercfg with a read-back, also for old snapshots without a value', async () => {
    engine.saveExtra('sys:cpuUnpark', { scheme: P1, CPMINCORES: '-', CPMAXCORES: '-' })
    h.marked.mockResolvedValue({ ok: false, error: 'o Windows nao manteve CPMINCORES' })
    expect((await system.revertCpuUnpark()).ok).toBe(false)
    expect(engine.getExtra('sys:cpuUnpark')).toBeTruthy() // kept for another try
    const script = h.marked.mock.calls[0][0]
    expect(script).toContain(`(DhDefault '${P1}' 'CPMINCORES')`)
    expect(script).toMatch(/throw "o Windows nao manteve/)
    expect(script).not.toMatch(/Remove-ItemProperty/) // administrators cannot write there
  })

  it('status follows the plan that is active now', async () => {
    expect(await system.cpuUnparkStatus(P1)).toBe(false)
    expect(h.cmd).not.toHaveBeenCalled()
    engine.saveExtra('sys:applied:optimizer:cpuUnpark', { at: 1 })
    h.cmd.mockResolvedValue({ code: 0, stdout: 'Max: 0x00000064\n AC: 0x0000000a\n DC: 0x00000064', stderr: '' })
    expect(await system.cpuUnparkStatus(P1)).toBe(false)
    h.cmd.mockResolvedValue({ code: 0, stdout: 'Max: 0x00000064\n AC: 0x00000064\n DC: 0x0000000a', stderr: '' })
    expect(await system.cpuUnparkStatus(P1)).toBe(true)
  })
})

describe('TCP stack', () => {
  const ok = { ok: true, out: 'DHSNAP|rsc|Enabled\nDHSNAP|rss|Enabled\nDHAFT|rsc|Disabled\nDHAFT|rss|Enabled' }

  it('does not tune a template no connection uses, but still restores it for older installs', async () => {
    h.marked.mockResolvedValue(ok)
    const r = await system.applyExtremeNetworkMod()
    expect(r.ok).toBe(true)
    expect(h.marked.mock.calls[0][0]).not.toMatch(/InternetCustom/)
    expect(r.msg).not.toMatch(/timestamps/i)
    h.marked.mockResolvedValue({ ok: true, out: 'DHAFT|rsc|Enabled' })
    await system.revertExtremeNetworkMod()
    expect(h.marked.mock.calls[1][0]).not.toMatch(/InternetCustom/)

    engine.saveExtra('sys:networkExtreme', { rsc: 'Enabled', rss: 'Enabled', timestamps: 'Allowed', autotuning: 'Normal' })
    await system.revertExtremeNetworkMod()
    expect(h.marked.mock.calls[2][0]).toMatch(/InternetCustom -Timestamps Allowed/)
  })

  it('status needs both the marker and RSC still off', async () => {
    h.ps.mockResolvedValue({ code: 0, stdout: 'Disabled', stderr: '' })
    expect(await system.networkExtremeStatus()).toBe(false)
    engine.saveExtra('sys:applied:optimizer:networkExtreme', { at: 1 })
    expect(await system.networkExtremeStatus()).toBe(true)
    h.ps.mockResolvedValue({ code: 0, stdout: 'Enabled', stderr: '' })
    expect(await system.networkExtremeStatus()).toBe(false)
  })
})
