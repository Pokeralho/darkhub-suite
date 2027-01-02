#!/usr/bin/env node
// Validates DarkHub packages exactly like the app does (schema + security rules + built-in tweak ids) and explains
// what each one changes. Usage: npm run hub:validate -- <file.darkhub.json> [more files...]
// Exit code 0 when every file is valid, 1 otherwise. Made for people and AI agents (Claude Code) alike.
import fs from 'node:fs'
import { validatePackage, resolvePackage, describeStep, textOf } from '../electron/services/hub/hubModel.js'

const { default: engine } = await import(new URL('../electron/services/optimizer/DeepTweaksEngine.js', import.meta.url))
const builtins = new Map(engine.listTweaks().map((t) => [t.id, { title: t.title, risk: t.risk, securityRelated: Boolean(t.securityRelated), internal: false }]))

const files = process.argv.slice(2).filter((a) => !a.startsWith('--'))
if (!files.length) {
  console.error('usage: npm run hub:validate -- <file.darkhub.json> [...]')
  process.exit(2)
}

let failed = 0
for (const file of files) {
  let text
  try { text = fs.readFileSync(file, 'utf8') } catch (e) { console.log(`\n✗ ${file}\n  cannot read: ${e.message}`); failed++; continue }
  const v = validatePackage(text, builtins)
  if (!v.ok) {
    failed++
    console.log(`\n✗ ${file}`)
    for (const e of v.errors) console.log(`  ${e.path}: ${e.message}`)
    continue
  }
  const pkg = v.pkg
  // describe every item as if all conditions matched, so the author sees the whole package
  const all = resolvePackage({ ...pkg, when: undefined, items: pkg.items.map(({ if: _if, ...it }) => it) }, {})
  console.log(`\n✓ ${file}`)
  console.log(`  ${pkg.id} v${pkg.version} · ${pkg.type} · risk ${v.risk} · ${pkg.items.length} item(s)`)
  console.log(`  ${textOf(pkg.name, 'en-US') || textOf(pkg.name, 'pt-BR')}`)
  if (pkg.when) console.log(`  only when: ${JSON.stringify(pkg.when)}`)
  for (const s of all.steps) {
    const d = describeStep(s, 'en-US', builtins)
    const cond = pkg.items[s.index].if ? `   [if ${JSON.stringify(pkg.items[s.index].if)}]` : ''
    console.log(`  ${String(s.index + 1).padStart(2)}. ${d.group}: ${d.title}${d.target ? ` -> ${d.target}` : ''}${cond}`)
  }
}
console.log(failed ? `\n${failed} of ${files.length} file(s) failed.` : `\nAll ${files.length} file(s) valid.`)
process.exit(failed ? 1 : 0)
