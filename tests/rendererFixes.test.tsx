// Screens that lost work, hid errors or approved things by accident (renderer audit, 0.10).
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { render, screen, cleanup, act, fireEvent, waitFor } from '@testing-library/react'
import React from 'react'
import { I18nProvider } from '../src/i18n/I18nProvider'
import { loadLocale } from '../src/i18n/store'
import HubApproval from '../src/components/hub/HubApproval'
import { chromeUserAgent } from '../src/components/EmbeddedSitePage'
import { readSensor } from '../src/utils/sensorReading'
import { activityText, pushActivity, startActivityLog, timeAgo, useRecentActivity } from '../src/hooks/useRecentActivity'
import TextEditor from '../src/pages/TextEditor'
import Library from '../src/pages/Library'
import Dashboard from '../src/pages/Dashboard'
import CustomScriptRunner from '../src/components/pstools/CustomScriptRunner'
import enCore from '../src/i18n/locales/en-US/core'

const ui = (node: React.ReactNode) => render(<I18nProvider>{node}</I18nProvider>)
const t = (key: string, pt: string) => enCore[key] ?? pt

beforeEach(async () => {
  cleanup()
  const store = new Map<string, string>([['darkhub.lang', 'en-US']])
  vi.stubGlobal('localStorage', { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => store.set(k, String(v)), removeItem: (k: string) => store.delete(k), clear: () => store.clear() })
  await loadLocale('en-US')
})
afterEach(() => { cleanup(); vi.unstubAllGlobals(); delete (window as any).darkhub })

describe('HubApproval', () => {
  const setup = () => {
    let emit: (m: any) => void = () => {}
    const answer = vi.fn()
    ;(window as any).darkhub = { hub: { onEvent: (cb: any) => { emit = cb; return () => {} }, mcp: { answer } } }
    ui(<HubApproval />)
    const ask = (id: string) => act(() => emit({ type: 'approval', id, client: 'bot', title: `Request ${id}`, preview: { ok: false } }))
    return { ask, answer }
  }
  it('focuses Decline, for every request in the queue', () => {
    const { ask, answer } = setup()
    ask('a'); ask('b')
    const deny = screen.getByText('Decline')
    expect(document.activeElement).toBe(deny)
    screen.getByText('Approve').focus()
    act(() => { screen.getByText('Approve').click() })
    expect(answer).toHaveBeenLastCalledWith({ id: 'a', ok: true })
    expect(screen.getByText('Request b')).toBeTruthy()
    expect(document.activeElement).toBe(screen.getByText('Decline'))
  })
  it('Escape denies', () => {
    const { ask, answer } = setup()
    ask('a')
    fireEvent.keyDown(document, { key: 'Escape' })
    expect(answer).toHaveBeenCalledWith({ id: 'a', ok: false })
    expect(screen.queryByRole('dialog')).toBeNull()
  })
})

describe('recent activity', () => {
  const Probe = () => <p data-testid="n">{useRecentActivity().activities.map((a) => a.label).join('|')}</p>
  it('records games while no screen shows the list, once each, and stops on unsubscribe', () => {
    const cbs: Record<string, (d: any) => void> = {}
    const off = vi.fn()
    ;(window as any).darkhub = { library: {
      onGameStarted: (cb: any) => { cbs.start = cb; return off }, onGameStopped: (cb: any) => { cbs.stop = cb; return off }, onActivityLogged: (cb: any) => { cbs.log = cb; return off }
    } }
    const stop = startActivityLog()
    cbs.start({ gameName: 'Doom' })
    cbs.log({ type: 'gameStarted', gameName: 'Doom' })
    cbs.stop({ gameName: 'Quake', durationSeconds: 600 })
    ui(<Probe />)
    expect(screen.getByTestId('n').textContent).toMatch(/^Quake\|Doom(\||$)/)
    expect(screen.getByTestId('n').textContent!.match(/Doom/g)).toHaveLength(1)
    act(() => pushActivity({ type: 'system', label: 'Pushed' }))
    expect(screen.getByTestId('n').textContent).toMatch(/^Pushed\|/)
    stop()
    expect(off).toHaveBeenCalledTimes(3)
  })
  it('builds its texts in the current language', () => {
    const e = { id: '1', timestamp: 0 }
    expect(activityText({ ...e, type: 'gameStopped', label: 'Doom', durationSeconds: 600 }, t)).toEqual({ label: 'Doom', sublabel: '10min session' })
    expect(activityText({ ...e, type: 'gameStarted', label: '' }, t)).toEqual({ label: 'Game', sublabel: 'Started' })
    expect(activityText({ ...e, type: 'bulkGamesImported', label: '5 jogos', count: 5 }, t).label).toBe('5 game(s) imported')
    expect(timeAgo(1000, t, 1000 + 5 * 60000)).toBe('5 min ago')
    expect(timeAgo(NaN, t)).toBe('')
  })
})

describe('Dashboard sensors', () => {
  it('tells waiting, missing, failed and measured apart', () => {
    expect(readSensor(undefined, undefined)).toBe('pending')
    expect(readSensor({ status: 'Disconnected', timestamp: 0 }, undefined)).toBe('pending')
    expect(readSensor({ status: 'Disconnected', timestamp: 5 }, null)).toBe('unavailable')
    expect(readSensor({ status: 'OK', timestamp: 5 }, null)).toBe('unavailable')
    expect(readSensor({ status: 'Error', timestamp: 5 }, null)).toBe('error')
    expect(readSensor({ status: 'OK', timestamp: 5 }, 0)).toBe(0)
  })
  it('shows "--" for a sensor this PC does not have, not an endless skeleton', async () => {
    let emit: (d: any) => void = () => {}
    ;(window as any).darkhub = { hardware: { startPolling: async () => {}, stopPolling: async () => {}, onUpdate: (cb: any) => { emit = cb; return () => {} } } }
    ui(<Dashboard />)
    const before = screen.queryAllByText('--').length // timer resolution: not a live sensor
    const none = { value: null, availability: 'unsupported' }
    act(() => emit({
      cpu: { status: 'OK', timestamp: 1, values: { currentLoad: { value: 12.34 } } },
      ram: { status: 'OK', timestamp: 1, values: { total: { value: 10 }, percent: { value: 50 } } },
      diskIo: { status: 'OK', timestamp: 1, values: { readBps: { value: 2048 }, writeBps: { value: 1024 }, activity: none } },
      network: { status: 'Disconnected', timestamp: 1, values: null },
      gpu: { status: 'OK', timestamp: 1, values: { gpus: [{ name: 'Test GPU', utilization: none }] } },
      latency: { status: 'Disconnected', timestamp: 1, values: { dpcsQueued: none } }
    }))
    // + disk activity, network, GPU, DPC
    expect(screen.getAllByText('--').length).toBe(before + 4)
    expect(screen.getAllByText('12.3').length).toBeGreaterThan(0)
  })
})

describe('drafts survive leaving the screen', () => {
  it('text editor', () => {
    const a = ui(<TextEditor />)
    fireEvent.change(document.querySelector('textarea')!, { target: { value: 'unsaved text' } })
    a.unmount()
    ui(<TextEditor />)
    expect(document.querySelector('textarea')!.value).toBe('unsaved text')
    expect(screen.getByText(/●/)).toBeTruthy()
  })
  it('PowerShell script', () => {
    const a = ui(<CustomScriptRunner />)
    fireEvent.change(document.querySelector('textarea')!, { target: { value: 'Get-Date' } })
    a.unmount()
    ui(<CustomScriptRunner />)
    expect(document.querySelector('textarea')!.value).toBe('Get-Date')
  })
  it('Tab indents but Shift+Tab leaves both editors', () => {
    for (const Screen of [TextEditor, CustomScriptRunner]) {
      const r = ui(<Screen />)
      const ta = document.querySelector('textarea')!
      expect(fireEvent.keyDown(ta, { key: 'Tab', shiftKey: true })).toBe(true)
      expect(fireEvent.keyDown(ta, { key: 'Tab' })).toBe(false)
      r.unmount()
    }
  })
})

it('Library reports a failed discovery', async () => {
  ;(window as any).darkhub = { library: { list: async () => ({ ok: true, games: [] }), onUpdated: () => () => {}, discover: async () => ({ ok: false, error: 'registry blocked' }) } }
  ui(<Library />)
  await act(async () => {})
  await act(async () => { screen.getAllByRole('button').find((b) => /discover|scan|find/i.test(b.textContent ?? ''))!.click() })
  await waitFor(() => expect(screen.getByText('registry blocked')).toBeTruthy())
})

it('embedded sites get the Chromium version that is running', () => {
  const ua = chromeUserAgent('Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) darkhub-suite/0.9.7 Chrome/152.0.7100.12 Electron/45.0.0 Safari/537.36')
  expect(ua).toContain('Chrome/152.0.0.0 ')
  expect(ua).not.toMatch(/Electron|darkhub/i)
})
