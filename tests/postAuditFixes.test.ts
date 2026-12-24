// @vitest-environment node
// Audit 0.10: features that reported success, or a clean result, when the work had failed.
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import crypto from 'node:crypto'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'

vi.mock('electron', () => ({ app: { getPath: () => os.tmpdir(), isPackaged: false }, ipcMain: { handle: () => {} }, BrowserWindow: { getAllWindows: () => [] } }))
vi.mock('../electron/services/LoggerService.js', () => ({ default: { info: () => {}, warn: () => {}, error: () => {}, track: (_m: string, _t: string, fn: () => unknown) => fn() } }))
const ps = vi.fn()
vi.mock('../electron/services/PowerShellRunner.js', async (orig) => ({ ...(await orig() as any), runPowerShell: (...a: unknown[]) => ps(...a) }))

// @ts-ignore plain JS module
const { default: SecurityService } = await import('../electron/services/SecurityService.js')
// @ts-ignore plain JS module
const { compressOperands, createArchiveOps } = await import('../electron/services/archive/archiveOps.js')
// @ts-ignore plain JS module
const { isValidWingetId, runInstallQueue } = await import('../electron/services/setup/installQueue.js')
// @ts-ignore plain JS module
const { WINGET } = await import('../electron/services/setup/wingetFallback.js')
// @ts-ignore plain JS module
const { describeNetworkAdapters } = await import('../electron/services/setup/hardwareSummary.js')
// @ts-ignore plain JS module
const { renewIp, tracertText } = await import('../electron/services/network/netDiagnostics.js')
// @ts-ignore plain JS module
const { createVaultAutoLock, normalizeAutoLockMinutes } = await import('../electron/services/vault/vaultAutoLock.js')
// @ts-ignore plain JS module
const { listGogGames } = await import('../electron/services/library/gogGames.js')
// @ts-ignore plain JS module
const { steamCoverUrls } = await import('../electron/services/CoverProviderService.js')
// @ts-ignore plain JS module
const { RealtimeProtection } = await import('../electron/services/realtime/RealtimeProtection.js')

const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), 'dh-audit10-'))
const waitFor = async (fn: () => boolean, ms = 5000) => {
  const end = Date.now() + ms
  while (!fn()) { if (Date.now() > end) throw new Error('timeout'); await new Promise((r) => setTimeout(r, 20)) }
}

describe('process scan and live connections', () => {
  beforeEach(() => ps.mockReset())

  it('a scan that timed out, failed or printed nothing is an error, never an empty (clean) result', async () => {
    ps.mockRejectedValueOnce(new Error('timed out'))
    expect(await SecurityService.scanRunningProcesses()).toMatchObject({ ok: false, error: 'timed out' })
    ps.mockResolvedValueOnce({ code: 1, stdout: '', stderr: 'boom' })
    expect(await SecurityService.scanRunningProcesses()).toMatchObject({ ok: false, error: 'boom' })
    ps.mockResolvedValueOnce({ code: 0, stdout: '', stderr: '' })
    expect((await SecurityService.scanRunningProcesses()).ok).toBe(false)
  })

  it('connections: failure is reported, and the script keeps names, states and every row', async () => {
    ps.mockResolvedValueOnce({ code: 1, stdout: '', stderr: 'denied' })
    expect((await SecurityService.getLiveNetworkConnections()).ok).toBe(false)
    const script = String(ps.mock.calls[0][0])
    expect(script).toContain('[int]$c.OwningProcess')
    expect(script).toContain('[string]$c.State')
    expect(script).not.toMatch(/-First \d+/)
  })
})

describe('archives', () => {
  it('each file is read from its own folder', () => {
    expect(compressOperands(['C:\\a\\one.txt', 'D:\\b\\two.txt', 'C:\\a\\-x.txt', 'C:\\A\\ONE.txt'])).toEqual(['-C', 'C:\\a', 'one.txt', './-x.txt', '-C', 'D:\\b', 'two.txt'])
  })
  it('files with the same name keep their folders; on different drives they are refused', () => {
    expect(compressOperands(['C:\\r\\a\\same.txt', 'C:\\r\\b\\Same.txt'])).toEqual(['-C', 'C:\\r', 'a/same.txt', 'b/Same.txt'])
    expect(() => compressOperands(['C:\\a\\same.txt', 'D:\\b\\same.txt'])).toThrow(/same\.txt/)
  })
  it('a failed compression leaves no partial archive, but never deletes one that already existed', async () => {
    const dir = tmp()
    const run = async (_t: string, args: string[]) => { fs.writeFileSync(args[args.indexOf('-f') + 1], 'half'); return { code: 1, stderr: 'cannot stat' } }
    const ops = createArchiveOps({ run, tar: 'tar' })
    const fresh = path.join(dir, 'new.zip'); const old = path.join(dir, 'old.zip')
    fs.writeFileSync(old, 'user file')
    await expect(ops.compress([path.join(dir, 'x')], fresh)).rejects.toThrow('cannot stat')
    await expect(ops.compress([path.join(dir, 'x')], old)).rejects.toThrow('cannot stat')
    expect(fs.existsSync(fresh)).toBe(false)
    expect(fs.existsSync(old)).toBe(true)
  })
  it('extracts every archive, each in its own folder, with one result per file', async () => {
    const dir = tmp()
    const run = vi.fn(async (_t: string, args: string[]) => (args[2].includes('bad') ? { code: 1, stderr: 'broken' } : { code: 0, stderr: '' }))
    const r = await createArchiveOps({ run, tar: 'tar' }).extract(['C:\\x\\a.zip', 'C:\\y\\a.tar.gz', 'C:\\x\\bad.7z'], dir)
    expect(r.ok).toBe(false)
    expect(r.results.map((x: any) => [path.basename(x.outputFile), x.ok])).toEqual([['a', true], ['a (2)', true], ['bad', false]])
    const one = await createArchiveOps({ run, tar: 'tar' }).extract(['C:\\x\\a.zip'], dir)
    expect(one.results[0].outputFile).toBe(dir)
  })
})

describe('post-install queue', () => {
  const queue = (codes: Record<string, number>, ids: string[]) => {
    const lines: string[] = []
    return runInstallQueue(ids, {
      isGithubApp: (r: string) => r === 'o/r',
      installGithub: async () => { throw new Error('no release') },
      installFromOfficialUrl: async () => 'reboot',
      runWinget: async (args: string[]) => ({ code: codes[args[3]] ?? 0, text: '' }),
      progress: (l: string) => lines.push(l)
    }).then((r: any) => ({ r, lines }))
  }
  it('accepts ids with a plus sign and refuses anything that could be an option', () => {
    expect(isValidWingetId('Notepad++.Notepad++')).toBe(true)
    expect(isValidWingetId('Xournal++.Xournal++')).toBe(true)
    for (const bad of ['--id', '+x', 'a b', 'a&b', '', null]) expect(isValidWingetId(bad)).toBe(false)
  })
  it('is ok only when nothing failed, and tells the outcomes apart', async () => {
    const { r, lines } = await queue({
      'A.Fail': 1603, 'A.Reboot': WINGET.REBOOT_TO_FINISH, 'A.First': WINGET.REBOOT_TO_INSTALL, 'A.Hash': WINGET.HASH_MISMATCH, 'A.Has': WINGET.ALREADY_INSTALLED
    }, ['A.Ok', 'A.Fail', 'A.Reboot', 'A.First', 'A.Hash', 'A.Has', 'gh:o/r', 'bad id'])
    expect(r).toEqual({ ok: false, installed: ['A.Ok'], already: ['A.Has'], reboot: ['A.Reboot', 'A.Hash'], failed: ['bad id', 'gh:o/r', 'A.Fail', 'A.First'] })
    expect(lines.filter((l) => l.startsWith('[AppStore] FALHA'))).toHaveLength(4)
    expect((await queue({}, ['A.Ok'])).r.ok).toBe(true)
    expect((await queue({}, ['bad id'])).r).toMatchObject({ ok: false, failed: ['bad id'] })
  })
  it('network cards show their real name and speed', () => {
    const out = describeNetworkAdapters([
      { iface: 'Wi-Fi', ifaceName: 'Intel Wireless', type: 'wireless', speed: 0, operstate: 'down', mac: 'a' },
      { iface: 'Loopback Pseudo-Interface 1', ifaceName: 'Loopback Pseudo-Interface 1', operstate: 'down' },
      { iface: 'Ethernet', ifaceName: 'Realtek GbE', type: 'wired', speed: 1000, operstate: 'up', mac: 'b' }
    ])
    expect(out.map((n: any) => [n.model, n.speedMbps])).toEqual([['Realtek GbE', 1000], ['Intel Wireless', null]])
  })
})

describe('network diagnostics', () => {
  const up = { Ethernet: [{ family: 'IPv4', internal: false, address: '10.0.0.5' }] }
  const apipa = { Ethernet: [{ family: 'IPv4', internal: false, address: '169.254.1.2' }] }

  it('tracert limits the wait per hop and keeps what was printed when it runs out of time', async () => {
    let args: string[] = []; let opts: any
    const r = await tracertText(async (_c: string, a: string[], o: any) => { args = a; opts = o; o.onStdout('  1  <1 ms  10.0.0.1\n'); throw new Error('timeout') }, 'example.com')
    expect(args).toContain('-w')
    expect(opts.timeoutMs).toBeGreaterThan(15 * 3 * 700)
    expect(r.ok).toBe(false)
    expect(r.output).toContain('10.0.0.1')
  })
  it('renew retries once and reports the adapter left without an address', async () => {
    const calls: any[] = []
    const run = async (_c: string, a: string[], o: any) => { calls.push([a.at(-1), o.timeoutMs]); return { code: 1, stdout: 'x', stderr: '' } }
    const states = [up, apipa, apipa]
    const r = await renewIp(run, { interfaces: () => states.shift() ?? apipa })
    expect(r).toMatchObject({ ok: false, lost: ['Ethernet'] })
    expect(calls.map((c) => c[0])).toEqual(['/release', '/renew', '/renew'])
    expect(calls[1][1]).toBeGreaterThanOrEqual(60000)
  })
  it('an unplugged second adapter does not turn a good renewal into a failure', async () => {
    const run = vi.fn(async () => ({ code: 1, stdout: 'media disconnected', stderr: '' }))
    expect(await renewIp(run, { interfaces: () => up })).toMatchObject({ ok: true, lost: [] })
    expect(run).toHaveBeenCalledTimes(2)
  })
})

describe('vault auto-lock', () => {
  beforeEach(() => { vi.useFakeTimers() })
  afterEach(() => { vi.useRealTimers() })

  it('starts with the saved minutes and locks when idle', async () => {
    const onExpire = vi.fn()
    const lock = createVaultAutoLock({ isUnlocked: () => true, onExpire, load: async () => 3, save: async () => {} })
    lock.touch() // unlocked before the config was read
    await lock.ready()
    expect([lock.minutes, lock.saved]).toEqual([3, true])
    vi.advanceTimersByTime(3 * 60000 - 1)
    expect(onExpire).not.toHaveBeenCalled()
    vi.advanceTimersByTime(1)
    expect(onExpire).toHaveBeenCalledTimes(1)
  })
  it('stores a new choice, reports a failed write and rejects nonsense', async () => {
    const save = vi.fn(async (_n: number) => {})
    const lock = createVaultAutoLock({ isUnlocked: () => false, onExpire: () => {}, load: async () => undefined, save })
    await lock.ready()
    expect([lock.minutes, lock.saved]).toEqual([10, false])
    expect(await lock.set(999)).toEqual({ ok: true })
    expect(save).toHaveBeenCalledWith(240)
    expect(lock.saved).toBe(true)
    save.mockRejectedValueOnce(new Error('disk full'))
    expect(await lock.set(5)).toEqual({ ok: false, error: 'disk full' })
    expect((await lock.set('x')).ok).toBe(false)
    expect(normalizeAutoLockMinutes(0)).toBe(0)
  })
})

describe('library', () => {
  it('finds GOG games on any drive from the registry, without DLCs, and prefers the exe GOG names', async () => {
    const a = tmp(); const b = tmp()
    fs.writeFileSync(path.join(a, 'game.exe'), '')
    fs.writeFileSync(path.join(a, 'goggame-1.info'), JSON.stringify({ playTasks: [{ path: 'tool.exe' }, { isPrimary: true, path: 'game.exe' }] }))
    const findExe = vi.fn(async (d: string) => path.join(d, 'found.exe'))
    const games = await listGogGames({ findExe, query: async () => ({ data: [{ id: '1', name: 'A', path: a, dependsOn: '' }, { id: '2', name: 'DLC', path: a, dependsOn: '1' }, { id: '3', name: 'B', path: b, dependsOn: '' }] }) })
    expect(games.map((g: any) => [g.name, path.basename(g.exePath)])).toEqual([['A', 'game.exe'], ['B', 'found.exe']])
  })
  it('Steam covers: hashed art of recent games first, old fixed addresses still tried', () => {
    const urls = steamCoverUrls(7, { asset_url_format: 'steam/apps/7/${FILENAME}?t=1', library_capsule: 'h/library_capsule.jpg', header: 'h/header.jpg' }, 'https://x/t.jpg')
    expect(urls[0]).toBe('https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/7/h/library_capsule.jpg?t=1')
    expect(urls.findIndex((u: string) => u.includes('library_600x900'))).toBeLessThan(urls.findIndex((u: string) => u.includes('header.jpg')))
    expect(steamCoverUrls(7, undefined, undefined)).toHaveLength(3)
  })
})

describe('real-time protection: files picked by hand', () => {
  const scan = async (cfg: any, clamav: any, content: Buffer, times = 1) => {
    const file = path.join(tmp(), 'a.exe')
    fs.writeFileSync(file, content)
    const prot = new RealtimeProtection({ getConfig: () => ({ folders: [], clamav: Boolean(clamav), autoQuarantine: false, maxFileMb: 1, allowHashes: [], ...cfg }), getHashDb: () => ({ lookup: () => null, get: () => null, has: () => false, match: () => null }), clamav, quarantine: {} })
    const events: any[] = []
    prot.on('event', (e: any) => events.push(e))
    for (let i = 1; i <= times; i++) { prot.scanNow([file]); await waitFor(() => events.filter((e) => /^scan-/.test(e.event)).length >= i) }
    return events
  }
  it('says that a clean file is clean, every time it is asked, and which engine looked', async () => {
    const events = await scan({}, null, crypto.randomBytes(64), 2)
    expect(events.filter((e) => e.event === 'scan-clean')).toHaveLength(2)
    expect(events[0]).toMatchObject({ level: 'action', antivirus: false })
    const withClam = await scan({}, { status: () => ({ database: true }), scan: async () => ({ detections: [] }) }, crypto.randomBytes(64))
    expect(withClam.at(-1)).toMatchObject({ event: 'scan-clean', antivirus: true })
  })
  it('says that a file over the size limit was not scanned', async () => {
    expect((await scan({}, null, Buffer.alloc(1048577))).at(-1)).toMatchObject({ event: 'scan-skipped', maxMb: 1 })
  })
})
