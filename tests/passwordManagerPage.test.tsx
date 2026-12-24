import { describe, it, expect, beforeEach, vi } from 'vitest'
import { render, screen, fireEvent, waitFor, cleanup, act } from '@testing-library/react'
import React from 'react'
import { I18nProvider } from '../src/i18n/I18nProvider'
import PasswordManager from '../src/pages/PasswordManager'

let onLocked: ((i?: any) => void) | null = null
let locked = false
const store = new Map<string, string>()

function mockVault(extra: Record<string, unknown> = {}) {
  const vault = {
    status: vi.fn(async () => ({ initialized: true, locked, autoLockMinutes: 10, autoLockSaved: true, unlockedVia: 'password', ...extra })),
    list: vi.fn(async () => ({ ok: true, entries: [{ id: '1', site: 'example.com', username: 'me', notes: 'pin card', createdAt: 1, updatedAt: 1 }] })),
    onLocked: vi.fn((cb: any) => { onLocked = cb; return () => { onLocked = null } }),
    update: vi.fn(async () => ({ ok: true })),
    remove: vi.fn(async () => ({ ok: true })),
    setAutoLockMinutes: vi.fn(async () => ({ ok: true }))
  }
  ;(window as any).darkhub = { vault }
  return vault
}
const open = async () => { render(<I18nProvider><PasswordManager /></I18nProvider>); await screen.findByText('example.com') }

describe('Password manager page', () => {
  beforeEach(() => {
    cleanup()
    locked = false
    store.clear()
    store.set('darkhub.lang', 'pt-BR')
    vi.stubGlobal('localStorage', { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => store.set(k, String(v)), removeItem: (k: string) => store.delete(k), clear: () => store.clear() })
  })

  it('stops showing the entries when the vault locks itself', async () => {
    mockVault()
    await open()
    locked = true
    await act(async () => onLocked?.({ reason: 'idle' }))
    await waitFor(() => expect(screen.queryByText('example.com')).toBeNull())
    expect(screen.getByText(/bloqueado por inatividade/)).toBeTruthy()
  })

  it('asks before deleting and names the site', async () => {
    const vault = mockVault()
    const ask = vi.fn(() => false)
    vi.stubGlobal('confirm', ask)
    await open()
    fireEvent.click(screen.getByRole('button', { name: /Remover|Excluir/ }))
    expect(ask).toHaveBeenCalledWith(expect.stringContaining('example.com'))
    expect(vault.remove).not.toHaveBeenCalled()
    ask.mockReturnValue(true)
    fireEvent.click(screen.getByRole('button', { name: /Remover|Excluir/ }))
    await waitFor(() => expect(vault.remove).toHaveBeenCalledTimes(1))
  })

  it('edits an entry, keeping the password when the field stays blank', async () => {
    const vault = mockVault()
    await open()
    fireEvent.click(screen.getByRole('button', { name: 'Editar' }))
    expect(screen.getByDisplayValue('pin card')).toBeTruthy()
    fireEvent.change(screen.getByDisplayValue('me'), { target: { value: 'me2' } })
    fireEvent.click(screen.getByRole('button', { name: 'Salvar alterações' }))
    await waitFor(() => expect(vault.update).toHaveBeenCalledWith({ id: '1', site: 'example.com', username: 'me2', notes: 'pin card' }))
  })

  it('hands the auto-lock choice of older versions to the main process once', async () => {
    store.set('darkhub.vault.autoLockMin', '45')
    const vault = mockVault({ autoLockSaved: false })
    await open()
    expect(vault.setAutoLockMinutes).toHaveBeenCalledWith(45)
  })
})
