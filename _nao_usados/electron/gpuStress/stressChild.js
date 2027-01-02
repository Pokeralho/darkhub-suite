// GPU stress test process. DarkHub starts itself again with `--darkhub-gpu-stress <base64 json>`; this process opens
// only the test window, with frame-rate limit and vsync off so the GPU is never idle waiting for the display.
// Protocol with the parent (GpuStressService): one JSON object per stdout line; the parent closing stdin ends the test.
import { app, BrowserWindow, ipcMain, screen } from 'electron'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { normalizeConfig } from './stressConfig.js'

const FLAG = '--darkhub-gpu-stress'
const here = path.dirname(fileURLToPath(import.meta.url))

export function isGpuStressChild(argv = process.argv) {
  return argv.includes(FLAG)
}

export function stressArgs(config) {
  return [FLAG, Buffer.from(JSON.stringify(config), 'utf8').toString('base64')]
}

function readConfig(argv) {
  try { return normalizeConfig(JSON.parse(Buffer.from(argv[argv.indexOf(FLAG) + 1] || '', 'base64').toString('utf8'))) } catch { return normalizeConfig({}) }
}

export function runGpuStressChild(argv = process.argv) {
  const config = readConfig(argv)
  app.commandLine.appendSwitch('disable-frame-rate-limit')
  app.commandLine.appendSwitch('disable-gpu-vsync')
  // Own Chromium profile: never shares (or locks) the main app's userData.
  try { app.setPath('userData', path.join(app.getPath('temp'), 'darkhub-gpustress')) } catch { /* default profile */ }

  const send = (msg) => { try { process.stdout.write(`${JSON.stringify(msg)}\n`) } catch { /* parent gone */ } }
  // The parent closing our stdin (Stop, temperature limit, DarkHub closing) ends the test.
  process.stdin.on('end', () => app.quit())
  process.stdin.on('error', () => app.quit())
  process.stdin.resume()

  app.on('window-all-closed', () => app.quit())
  app.whenReady().then(() => {
    const area = screen.getPrimaryDisplay().workAreaSize
    // Windowed: the preset's size when it fits, otherwise 16:9 inside the work area (the test renders at the preset's
    // resolution either way, so the score does not depend on the window).
    const scale = Math.min(1, (area.width * 0.9) / config.width, (area.height * 0.9) / config.height)
    const win = new BrowserWindow({
      width: Math.round(config.width * scale),
      height: Math.round(config.height * scale),
      useContentSize: true,
      fullscreen: config.fullscreen,
      backgroundColor: '#05070a',
      title: 'DarkHub GPU Stress Test',
      autoHideMenuBar: true,
      webPreferences: {
        preload: path.join(here, 'stressPreload.cjs'),
        contextIsolation: true,
        sandbox: true,
        backgroundThrottling: false
      }
    })
    ipcMain.on('gpustress:report', (_e, msg) => {
      send(msg)
      if (msg?.type === 'done') setTimeout(() => app.quit(), 300)
    })
    win.webContents.on('render-process-gone', (_e, d) => { send({ type: 'error', error: `renderer: ${d?.reason || 'gone'}` }); app.quit() })
    win.webContents.on('before-input-event', (_e, input) => { if (input.type === 'keyDown' && input.key === 'Escape') win.close() })
    win.loadFile(path.join(here, 'stress.html'), { hash: encodeURIComponent(JSON.stringify(config)) })
    send({ type: 'started', pid: process.pid })
  })
}
