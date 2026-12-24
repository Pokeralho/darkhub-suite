import React from 'react'
import { it, expect, vi, afterEach } from 'vitest'
import { render, screen, fireEvent, cleanup, waitFor } from '@testing-library/react'
import YoutubeDownloader from '../src/pages/YoutubeDownloader'
import { I18nProvider } from '../src/i18n/I18nProvider'

afterEach(cleanup)

const info = { id: 'A', title: 'Video A', isPlaylist: false, formats: [], thumbnail: null, duration: 10 }

it('downloads the video on screen, not what is in the box, and shows the result after leaving and coming back', async () => {
  localStorage.setItem('dh.locale', 'pt-BR')
  let finish: (v: any) => void = () => {}
  const download = vi.fn(() => new Promise((r) => { finish = r }))
  ;(window as any).darkhub = {
    youtube: {
      onProgress: () => () => {}, engine: async () => ({ ok: true, version: '1' }), download, cancel: vi.fn(), showLast: vi.fn(),
      getVideoInfo: async () => ({ ok: true, info })
    },
    dialog: { selectFolder: async () => ({ canceled: false, folderPath: 'C:\\x' }) }
  }
  const ui = () => render(<I18nProvider><YoutubeDownloader /></I18nProvider>)
  const first = ui()
  const box = await waitFor(() => first.container.querySelector('input')!)
  fireEvent.change(box, { target: { value: 'https://youtu.be/AAAAAAAAAAA' } })
  fireEvent.keyDown(box, { key: 'Enter' })
  await screen.findByText('Video A')
  fireEvent.change(box, { target: { value: 'https://youtu.be/BBBBBBBBBBB' } })
  const btn = screen.getAllByRole('button').find((b) => /^(Baixar|Download)/.test(b.textContent!.trim()))!
  fireEvent.click(btn)
  await waitFor(() => expect(download).toHaveBeenCalled())
  expect((download.mock.calls as any)[0][0].url).toBe('https://youtu.be/AAAAAAAAAAA')

  first.unmount()
  const second = ui()
  expect(await second.findByRole('progressbar')).toBeTruthy()
  finish({ ok: true, count: 1, failed: 0, existing: 0 })
  expect(await second.findByText(/Arquivo salvo|File saved/)).toBeTruthy()
  expect(second.queryByRole('progressbar')).toBeNull()

})
