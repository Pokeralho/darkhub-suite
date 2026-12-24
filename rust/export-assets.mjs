// Exports what the Rust edition shares with the Electron one: strings (both languages) and the icon set.
// Run from the repository root: node rust/export-assets.mjs
import fs from 'node:fs'
import path from 'node:path'
import { createServer } from 'vite'
import { renderToStaticMarkup } from 'react-dom/server'
import { createElement } from 'react'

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
  const icons = await vite.ssrLoadModule('/src/components/icons/index.tsx')
  const svg = {}
  for (const [name, C] of Object.entries(icons)) {
    if (typeof C !== 'function') continue
    try { svg[name] = renderToStaticMarkup(createElement(C, { size: 24 })).replaceAll('currentColor', '#fff').replace(/ (class|aria-hidden|focusable)="[^"]*"/g, '') } catch { /* not an icon */ }
  }
  fs.writeFileSync(path.join(out, 'icons.json'), JSON.stringify(svg, null, 0))
  console.log('icons', Object.keys(svg).length)
} finally { await vite.close() }
