// Audit 0.10: OptiScaler choices, library profile fields, launching with the Guardian off and the Frame Pacer page.
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import React from 'react'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { EventEmitter } from 'node:events'
import { I18nProvider } from '../src/i18n/I18nProvider'
import FramePacer from '../src/pages/FramePacer'
import { parseTags } from '../src/components/library/GameEditorModal'
// @ts-ignore plain JS module
import { loadLibrary, upsertGame, updateGame } from '../electron/libraryStore.js'
// @ts-ignore plain JS module
import { createPlainLauncher } from '../electron/services/library/launchGame.js'
// @ts-ignore plain JS module
import { registerOptiScalerIPC } from '../electron/optiscalerManager.js'

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dh-gametools-'))

describe('library', () => {
  it('keeps the frame generation choice, the Steam AppID and the TCP opt-in', async () => {
    const app = { getPath: () => dir }
    const { game } = await upsertGame(app, {
      name: 'G', exePath: 'C:\\G\\g.exe', steamAppId: '1422450',
      optiscaler: { enabled: true, applyOnLaunch: true, frameGen: 'fsrfg' }, profiles: [{ id: 'a', name: 'A', tweaks: { tcpStack: true } }]
    })
    await updateGame(app, game.id, () => {})
    const [g] = (await loadLibrary(app)).games
    expect(g.optiscaler).toMatchObject({ applyOnLaunch: true, frameGen: 'fsrfg' })
    expect(String(g.steamAppId)).toBe('1422450')
    expect(g.profiles[0].tweaks.tcpStack).toBe(true)
    const { game: other } = await upsertGame(app, { name: 'H', exePath: 'C:\\G\\h.exe', optiscaler: { frameGen: 'evil' }, profiles: [{ id: 'b', name: 'B', tweaks: {} }] })
    expect(other.optiscaler.frameGen).toBeUndefined()
    expect(other.profiles[0].tweaks.tcpStack).toBe(false)
  })

  it('parses tags only when asked, so commas survive typing', () => {
    expect(parseTags('fps, co-op ,, rpg,')).toEqual(['fps', 'co-op', 'rpg'])
  })

  it('the editor offers only what the OptiScaler manager accepts', () => {
    const editor = fs.readFileSync('src/components/library/GameEditorModal.tsx', 'utf8')
    const manager = fs.readFileSync('electron/optiscalerManager.js', 'utf8')
    const list = (name: string) => [...(new RegExp(`${name}[^=]*= \\[([\\s\\S]*?)\\n?\\]`).exec(editor)?.[1] ?? '').matchAll(/'([a-z0-9_.]+)'/gi)].map((m) => m[1])
    const accepted = (re: RegExp) => [...(re.exec(manager)?.[1] ?? '').matchAll(/'([^']+)'/g)].map((m) => m[1])
    const inputs = accepted(/const inputApi = normalizeChoice\([^[]*\[([^\]]*)\]/)
    expect(inputs.length).toBeGreaterThan(2)
    expect(list('INPUT_APIS').filter((v) => inputs.includes(v)).sort()).toEqual([...inputs].sort())
  })
})

describe('launch with the Latency Guardian off', () => {
  it('opens the game without the profile and says so', async () => {
    const proc: any = Object.assign(new EventEmitter(), { pid: 42 })
    const spawnImpl = vi.fn(() => { queueMicrotask(() => proc.emit('spawn')); return proc })
    const launch = createPlainLauncher({ app: {}, getLibraryStore: null, broadcast: vi.fn(), spawnImpl }, () => 'latency-service-disabled')
    const r = await launch({ exePath: 'C:\\G\\g.exe', args: '-w "a b"' })
    expect(r).toMatchObject({ ok: true, pid: 42, profileSkipped: 'latency-service-disabled' })
    expect(spawnImpl.mock.calls[0]).toEqual(['C:\\G\\g.exe', ['-w', 'a b'], expect.anything()])
    expect((await launch({ exePath: 'C:\\G\\g.exe' })).ok).toBe(false) // still running
    proc.emit('exit', 0)
    await new Promise((res) => setTimeout(res, 0))
    const failing = createPlainLauncher({ app: {}, broadcast: vi.fn(), spawnImpl: () => { const p: any = new EventEmitter(); queueMicrotask(() => p.emit('error', new Error('ENOENT'))); return p } }, () => 'x')
    expect(await failing({ exePath: 'C:\\no.exe' })).toEqual({ ok: false, error: 'ENOENT' })
  })
})

describe('OptiScaler analysis', () => {
  const analyze = (payload: any, game: any) => {
    const handlers: Record<string, any> = {}
    registerOptiScalerIPC({
      app: { getPath: () => dir, getAppPath: () => dir, isPackaged: false },
      ipcMain: { handle: (c: string, fn: any) => { handlers[c] = fn } },
      getLibraryStore: async () => ({ loadLibrary: async () => ({ games: [game] }) })
    })
    return handlers['optiscaler:analyze']({}, payload)
  }

  it('uses the saved frame generation when the caller does not send one', async () => {
    const gameDir = path.join(dir, 'game'); fs.mkdirSync(gameDir, { recursive: true })
    const exePath = path.join(gameDir, 'g.exe')
    const pe = Buffer.alloc(512); pe.write('MZ'); pe.writeUInt32LE(0x80, 0x3c); pe.write('PE\0\0', 0x80, 'latin1'); pe.writeUInt16LE(0x8664, 0x84); pe.writeUInt16LE(0x20b, 0x98)
    fs.writeFileSync(exePath, pe)
    const game = { id: 'g', name: 'G', exePath, optiscaler: { frameGen: 'fsrfg', applyOnLaunch: true } }
    const r = await analyze({ game, exePath }, game)
    const a = r.analysis ?? r
    expect(a.frameGen?.mode).toBe('fsrfg')
    expect((await analyze({ game, exePath, frameGen: 'off' }, game).then((x: any) => x.analysis ?? x)).frameGen.mode).toBe('off')
  }, 30000)
})

describe('Frame Pacer page', () => {
  const base = { isRunning: false, targetFps: 0, pacingMode: 'flatline', targetFrametimeMs: 0, currentFps: 0, avgFps: 0, low1Percent: 0, low01Percent: 0, currentFrametimeMs: 0, frametimeJitterMs: 0, stutterCount: 0, activeGame: null, history: [] }
  let push: (m: any) => void
  let start: any
  beforeEach(() => {
    cleanup()
    const store = new Map<string, string>([['darkhub.lang', 'pt-BR']])
    vi.stubGlobal('localStorage', { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => store.set(k, String(v)), removeItem: (k: string) => store.delete(k), clear: () => store.clear() })
    start = vi.fn(async () => ({ ok: false, isRunning: false, error: 'helper ausente' }))
    ;(window as any).darkhub = {
      framepacer: {
        getMetrics: async () => base, getOverlayStatus: async () => ({ isOpen: false, clickThrough: false, config: {} }),
        onMetrics: (cb: any) => { push = cb; return () => {} }, start, stop: async () => ({ ok: true, isRunning: false }),
        updateConfig: async () => ({ ok: true }), lowLatencyStatus: async () => ({ ok: true })
      }
    }
  })

  it('shows why it could not start and keeps "unlimited" as unlimited', async () => {
    render(<I18nProvider><FramePacer /></I18nProvider>)
    await new Promise((r) => setTimeout(r, 0))
    fireEvent.click(screen.getByRole('button', { name: /Ativar FramePacer/ }))
    expect((await screen.findByRole('alert')).textContent).toContain('helper ausente')
    expect(start.mock.calls[0][0].targetFps).toBe(0)
  })

  it('explains a refused game instead of waiting forever', async () => {
    render(<I18nProvider><FramePacer /></I18nProvider>)
    await waitFor(() => expect(push).toBeTypeOf('function'))
    React.act(() => push({ ...base, isRunning: true, hasLiveTelemetry: false, activeGame: 'cs2.exe', injectStatus: 'refused:anticheat' }))
    expect((await screen.findByRole('status')).textContent).toMatch(/cs2\.exe.*anti-cheat/)
    React.act(() => push({ ...base, isRunning: false, error: 'o limitador fechou' }))
    expect((await screen.findByRole('alert')).textContent).toContain('o limitador fechou')
  })
})
