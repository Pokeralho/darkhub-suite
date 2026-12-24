// @vitest-environment node
import { it, expect } from 'vitest'
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'

it('the save manifest indexer runs as its own process with the installed YAML parser', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dh-man-'))
  try {
    fs.writeFileSync(path.join(dir, 'm.yaml'), 'Game A:\n  files:\n    <base>/save:\n      tags: [save]\n  steam:\n    id: 10\nLinux only:\n  files:\n    <xdgData>/x:\n      when: [{ os: linux }]\n')
    const out = execFileSync(process.execPath, ['electron/services/saves/manifestIndexer.js', path.join(dir, 'm.yaml'), path.join(dir, 'i.json')], { encoding: 'utf8' })
    expect(JSON.parse(out)).toEqual({ ok: true, games: 1 })
    expect(JSON.parse(fs.readFileSync(path.join(dir, 'i.json'), 'utf8'))[0]).toMatchObject({ name: 'Game A', steamId: 10 })
  } finally { fs.rmSync(dir, { recursive: true, force: true }) }
})
