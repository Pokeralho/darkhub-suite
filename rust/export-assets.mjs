// Exports what the Rust edition shares with the Electron one: strings (both languages). The icons are its own: core/assets/icons.py.
// Run from the repository root: node rust/export-assets.mjs
import fs from 'node:fs'
import path from 'node:path'
import { createServer } from 'vite'

// true only for the Electron edition: its installed copy always runs as administrator, and it shows a dash for no value
const adapt = (v) => v.replace(/ \((o app instalado já|the installed app already)[^)]*\)/, '').replace(/—\.$/, '--.')
const out = path.resolve('rust/core/assets')
const vite = await createServer({ server: { middlewareMode: true, hmr: false, ws: false }, appType: 'custom', logLevel: 'error', optimizeDeps: { noDiscovery: true } })
try {
  for (const lang of ['pt-BR', 'en-US']) {
    const all = {}
    for (const f of fs.readdirSync(`src/i18n/locales/${lang}`).sort()) {
      if (f === 'index.ts') continue
      const m = await vite.ssrLoadModule(`/src/i18n/locales/${lang}/${f}`)
      for (const [k, v] of Object.entries(m.default ?? {})) if (typeof v === 'string') all[k] = v
    }
    const eager = await vite.ssrLoadModule(`/src/i18n/locales/${lang}/index.ts`)
    Object.assign(all, eager.default ?? {})
    fs.writeFileSync(path.join(out, 'i18n', `${lang}.json`), JSON.stringify(all, (_, v) => (typeof v === 'string' ? adapt(v) : v)))
    console.log(lang, Object.keys(all).length)
  }
} finally { await vite.close() }
