// SSH screen: unsaved editor text, forced read-only, password on split, replay answers, keyboard access.
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { render, screen, cleanup, act, fireEvent, waitFor } from '@testing-library/react'
import React from 'react'
import { EditorView } from '@codemirror/view'
import { Terminal } from '@xterm/xterm'
import { I18nProvider } from '../src/i18n/I18nProvider'
import { loadLocale } from '../src/i18n/store'
import EditorTabView from '../src/components/ssh/EditorTabView'
import SshClient from '../src/pages/SshClient'
import { replayAndWire } from '../src/components/ssh/terminalReplay'
import { closeTab, getEditorDraft, getSshState, hasOneOffPassword, openEditor, openTerminal, type EditorTab, type TermTab } from '../src/components/ssh/sshStore'

vi.mock('../src/components/ssh/TerminalPane', () => ({ default: ({ pane }: any) => <div>pane {pane.title}</div> }))

const file = { ok: true, path: '/etc/a.conf', content: 'one\ntwo', encoding: 'utf-8', eol: 'lf', bom: false, size: 7, mtimeMs: 1, mode: 420, readOnly: false }
let ssh: any

beforeEach(async () => {
  const store = new Map<string, string>([['darkhub.lang', 'en-US'], ['darkhub.ssh.modeHintSeen', '1']])
  vi.stubGlobal('localStorage', { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => store.set(k, String(v)), removeItem: (k: string) => store.delete(k), clear: () => store.clear() })
  // CodeMirror measures text, which jsdom does not implement
  Range.prototype.getClientRects = () => [] as any
  Range.prototype.getBoundingClientRect = () => ({ left: 0, right: 0, top: 0, bottom: 0, width: 0, height: 0 }) as any
  ssh = {
    on: () => () => {}, disconnect: vi.fn(async () => ({ ok: true })), sftpClose: vi.fn(async () => ({ ok: true })),
    sftpReadText: vi.fn(async () => ({ ...file })), sftpWriteText: vi.fn(async () => ({ ok: true, mtimeMs: 2, size: 9 })),
    getState: vi.fn(async () => ({
      ok: true, credentials: [{ id: 'c1', label: 'key' }], groups: [{ id: 'g1', name: 'Prod' }], snippets: [], packages: [], tunnels: [], knownHosts: [], sessionLogs: [], sessions: [], pendingHostKeys: [], pendingAuth: [],
      hosts: [{ id: 'h1', label: 'web', hostname: '10.0.0.1', username: 'root', port: 22, tags: [], credentialId: null, groupId: null, osIcon: 'linux' }, { id: 'h2', label: 'db', hostname: '10.0.0.2', username: 'root', port: 22, tags: [], credentialId: 'c1', groupId: null, osIcon: 'linux' }],
      settings: { terminal: { keyMode: 'simple', defaultThemeId: 'darkhub-midnight', confirmClose: false } }
    }))
  }
  ;(window as any).darkhub = { ssh }
  await loadLocale('en-US')
})
afterEach(() => { cleanup(); for (const tb of [...getSshState().tabs]) closeTab(tb.id); vi.unstubAllGlobals() })

const editorTab = () => getSshState().tabs.find((x) => x.kind === 'editor') as EditorTab
const mountEditor = async () => {
  const r = render(<I18nProvider><EditorTabView tab={editorTab()} visible /></I18nProvider>)
  await act(async () => {})
  const cm = EditorView.findFromDOM(document.querySelector('.cm-editor') as HTMLElement)!
  return { ...r, cm }
}
const type = (cm: EditorView, text: string) => act(() => { cm.dispatch({ changes: { from: cm.state.doc.length, insert: text } }) })

describe('SFTP text editor', () => {
  it('keeps unsaved text when the screen is left, still checks for conflicts, and forgets it when the tab closes', async () => {
    openEditor('s1', 'remote', '/etc/a.conf', 'web')
    const id = editorTab().id
    const a = await mountEditor()
    type(a.cm, '\nmine')
    a.unmount()
    expect(editorTab().dirty).toBe(true)
    const b = await mountEditor()
    expect(b.cm.state.doc.toString()).toBe('one\ntwo\nmine')
    expect(ssh.sftpReadText).toHaveBeenCalledTimes(1)
    await act(async () => { screen.getByText('Save').click() })
    expect(ssh.sftpWriteText.mock.calls[0][0]).toMatchObject({ content: 'one\ntwo\nmine', expectedMtimeMs: 1, expectedSize: 7 })
    expect(editorTab().dirty).toBe(false)
    b.unmount()
    expect(getEditorDraft(id)).toBeUndefined()

    const c = await mountEditor()
    type(c.cm, 'x')
    act(() => closeTab(id))
    c.unmount()
    expect(getEditorDraft(id)).toBeUndefined()
  })
  it('text typed while a save runs stays unsaved', async () => {
    openEditor('s1', 'remote', '/etc/a.conf', 'web')
    let done: (v: any) => void = () => {}
    ssh.sftpWriteText.mockImplementation(() => new Promise((r) => { done = r }))
    const { cm } = await mountEditor()
    type(cm, '1')
    await act(async () => { screen.getByText('Save').click() })
    type(cm, '2')
    await act(async () => { done({ ok: true, mtimeMs: 2, size: 8 }) })
    expect(editorTab().dirty).toBe(true)
  })
  it('a binary file opened anyway is read-only even when the server says it can be written', async () => {
    openEditor('s1', 'remote', '/bin/ls', 'web')
    ssh.sftpReadText.mockImplementation(async ({ force }: any) => (force ? { ...file } : { ok: false, code: 'BINARY', error: 'binary' }))
    const { cm } = await mountEditor()
    await act(async () => { screen.getByText(/read-only|read only/i).click() })
    await act(async () => {})
    expect(cm.state.doc.toString()).toBe('one\ntwo')
    expect(cm.state.readOnly).toBe(true)
  })
})

describe('SSH screen', () => {
  const split = async (label: string) => {
    openTerminal('h2', 'db')
    render(<I18nProvider><SshClient /></I18nProvider>)
    await waitFor(() => screen.getByText(/pane db/))
    fireEvent.click(screen.getByTitle('Ctrl+Shift+D'))
    await act(async () => { screen.getAllByText(label).pop()!.closest('button')!.click() })
    return () => (getSshState().tabs.find((x) => x.kind === 'terminal') as TermTab).panes
  }
  it('asks for the password when splitting to a host without a credential', async () => {
    const panes = await split('web')
    expect(panes()).toHaveLength(1)
    const input = document.querySelector('input[type=password]') as HTMLInputElement
    fireEvent.change(input, { target: { value: 'pw' } })
    fireEvent.keyDown(input, { key: 'Enter' })
    expect(panes()).toHaveLength(2)
    expect(hasOneOffPassword(panes()[1].sessionId)).toBe(true)
  })
  it('splits at once when the host has a credential', async () => {
    const panes = await split('db')
    expect(document.querySelector('input[type=password]')).toBeNull()
    expect(panes()).toHaveLength(2)
  })
  it('tabs and host groups are real buttons with names', async () => {
    openTerminal('h2', 'db')
    render(<I18nProvider><SshClient /></I18nProvider>)
    await waitFor(() => screen.getByText(/pane db/))
    const tabs = screen.getAllByRole('tab')
    expect(tabs.map((x) => [x.tagName, x.getAttribute('aria-selected')])).toEqual([['BUTTON', 'false'], ['BUTTON', 'true']])
    fireEvent.click(tabs[0])
    const group = screen.getByRole('button', { name: /^Prod/ })
    fireEvent.click(group)
    expect(group.getAttribute('aria-pressed')).toBe('true')
    expect(screen.getByRole('button', { name: 'Delete group Prod' })).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Close db' }))
    expect(getSshState().tabs).toHaveLength(0)
  })
})

it('replayed output never types its answers into the live shell', async () => {
  const send = vi.fn()
  const xt = new Terminal()
  const query = '\x1b[c' // "what are you?": xterm answers through onData
  replayAndWire(xt, `old output${query}`, send)
  await new Promise<void>((r) => xt.write('', r))
  expect(send).not.toHaveBeenCalled()
  await new Promise<void>((r) => xt.write(query, r))
  expect(send).toHaveBeenCalledTimes(1)
  xt.dispose()
})
