import fs from 'node:fs'
import { HubService } from '../services/hub/HubService.js'
import { MAX_PACKAGE_BYTES } from '../services/hub/hubModel.js'
import DeepTweaksEngine from '../services/optimizer/DeepTweaksEngine.js'

/** `hub:*`: DarkHub packages (modules/presets) from files: inspect (dry run), install, uninstall, export this PC. */
export function registerHubIPC({ app, ipcMain, dialog, BrowserWindow, logger } = {}) {
  const svc = new HubService({ app, tweaks: DeepTweaksEngine })
  const handle = (channel, fn) => ipcMain.handle(channel, async (event, payload) => {
    try { return await fn(payload ?? {}, event) } catch (err) {
      logger?.error?.('Hub', `${channel}: ${err?.message ?? err}`)
      return { ok: false, error: err?.message ?? String(err) }
    }
  })
  const text = (p) => (typeof p.text === 'string' ? p.text : '')

  handle('hub:list', () => svc.list())
  handle('hub:hardware', async ({ force }) => ({ ok: true, hardware: await svc.hardware(Boolean(force)) }))
  handle('hub:builtins', () => ({ ok: true, builtins: [...svc.builtins()].map(([id, b]) => ({ id: `darkhub:${id}`, ...b })) }))
  handle('hub:inspect', (p) => svc.inspect(text(p), p.lang === 'en-US' ? 'en-US' : 'pt-BR'))
  handle('hub:install', (p) => svc.install(text(p)))
  handle('hub:uninstall', ({ id }) => svc.uninstall(String(id || '')))
  handle('hub:exportMine', ({ name, github }) => svc.exportMine({ name, github }))
  handle('hub:openFile', async (_p, event) => {
    const r = await dialog.showOpenDialog(BrowserWindow.fromWebContents(event.sender), { properties: ['openFile'], filters: [{ name: 'DarkHub', extensions: ['json'] }] })
    if (r.canceled || !r.filePaths[0]) return { ok: true, canceled: true }
    const st = fs.statSync(r.filePaths[0])
    if (st.size > MAX_PACKAGE_BYTES) return { ok: false, error: 'Arquivo maior que 512 KB.' }
    return { ok: true, text: fs.readFileSync(r.filePaths[0], 'utf8'), file: r.filePaths[0] }
  })
  handle('hub:saveFile', async ({ text: content, name }, event) => {
    const r = await dialog.showSaveDialog(BrowserWindow.fromWebContents(event.sender), { defaultPath: `${String(name || 'preset').replace(/[^\w.-]/g, '_')}.darkhub.json`, filters: [{ name: 'DarkHub', extensions: ['json'] }] })
    if (r.canceled || !r.filePath) return { ok: true, canceled: true }
    fs.writeFileSync(r.filePath, String(content || ''), 'utf8')
    return { ok: true, file: r.filePath }
  })
}

export default registerHubIPC
