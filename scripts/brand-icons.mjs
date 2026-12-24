// Draws every raster of the brand mark from one geometry: app icon (png + ico), extension icons and the SVGs in docs/brand.
// Run: node scripts/brand-icons.mjs
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import sharp from 'sharp'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const INK = '#0c0b0a'
const IVORY = '#efe5d0'

/**
 * The eclipse: a ring that thins out towards the bottom and one bead of light on its thinnest point (the "hub").
 * Same numbers as DarkHubMark in src/components/icons. `heavy` thickens the thin side for 16-32 px.
 */
export function mark(heavy = false) {
  const inner = heavy ? { c: [11.35, 12.65], r: 6.9 } : { c: [11.05, 12.95], r: 7.7 }
  const bead = heavy ? 3.5 : 3.1
  const circle = (x, y, r) => `M${x - r} ${y}a${r} ${r} 0 1 0 ${2 * r} 0a${r} ${r} 0 1 0 ${-2 * r} 0Z`
  // the ring is cut around the bead so it reads as a separate body
  return { ring: circle(12, 12, 9.5) + circle(inner.c[0], inner.c[1], inner.r), bead: [5.9, 18.1, bead], gap: bead + (heavy ? 1.3 : 1.15) }
}

const glyph = (m, color) => `<mask id="m"><rect width="24" height="24" fill="#fff"/><circle cx="${m.bead[0]}" cy="${m.bead[1]}" r="${m.gap}" fill="#000"/></mask>
<path d="${m.ring}" fill="${color}" fill-rule="evenodd" mask="url(#m)"/><circle cx="${m.bead[0]}" cy="${m.bead[1]}" r="${m.bead[2]}" fill="${color}"/>`

function tile(size) {
  const small = size <= 32
  const s = small ? 0.8 : 0.66
  const off = 12 - 12 * s
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}" viewBox="0 0 24 24">
<defs><radialGradient id="g" gradientUnits="userSpaceOnUse" cx="7.8" cy="16.2" r="12"><stop offset="0" stop-color="${IVORY}" stop-opacity=".2"/><stop offset="1" stop-color="${IVORY}" stop-opacity="0"/></radialGradient></defs>
<rect x=".25" y=".25" width="23.5" height="23.5" rx="5.6" fill="${INK}"/>
${small ? '' : `<rect x=".25" y=".25" width="23.5" height="23.5" rx="5.6" fill="url(#g)"/>`}
<rect x=".375" y=".375" width="23.25" height="23.25" rx="5.5" fill="none" stroke="${IVORY}" stroke-opacity=".16" stroke-width=".25"/>
<g transform="translate(${off + 0.2} ${off - 0.2}) scale(${s})">${glyph(mark(small), IVORY)}</g></svg>`
}

const png = (size) => sharp(Buffer.from(tile(size)), { density: Math.max(72, (72 * size) / 24) }).resize(size, size).png().toBuffer()

/** 32-bit DIB for every size but 256 (old shell code and NSIS read only that one as PNG). */
async function dib(size) {
  const px = await sharp(await png(size)).ensureAlpha().raw().toBuffer()
  const head = Buffer.alloc(40)
  head.writeUInt32LE(40, 0); head.writeInt32LE(size, 4); head.writeInt32LE(size * 2, 8); head.writeUInt16LE(1, 12); head.writeUInt16LE(32, 14)
  const body = Buffer.alloc(size * size * 4)
  for (let y = 0; y < size; y++) for (let x = 0; x < size; x++) {
    const s = (y * size + x) * 4
    const d = ((size - 1 - y) * size + x) * 4
    body[d] = px[s + 2]; body[d + 1] = px[s + 1]; body[d + 2] = px[s]; body[d + 3] = px[s + 3]
  }
  return Buffer.concat([head, body, Buffer.alloc(Math.ceil(size / 32) * 4 * size)])
}

async function ico() {
  const sizes = [16, 24, 32, 48, 64, 128, 256]
  const images = await Promise.all(sizes.map((s) => (s === 256 ? png(s) : dib(s))))
  const dir = Buffer.alloc(6 + 16 * sizes.length)
  dir.writeUInt16LE(1, 2); dir.writeUInt16LE(sizes.length, 4)
  let at = dir.length
  sizes.forEach((s, i) => {
    const e = 6 + 16 * i
    dir[e] = s % 256; dir[e + 1] = s % 256
    dir.writeUInt16LE(1, e + 4); dir.writeUInt16LE(32, e + 6); dir.writeUInt32LE(images[i].length, e + 8); dir.writeUInt32LE(at, e + 12)
    at += images[i].length
  })
  return Buffer.concat([dir, ...images])
}

const out = (rel, data) => { fs.mkdirSync(path.dirname(path.join(root, rel)), { recursive: true }); fs.writeFileSync(path.join(root, rel), data); console.log(rel) }
const icon = await ico()
out('build/icon.ico', icon)
out('electron/assets/icon.ico', icon)
out('build/icon.png', await png(512))
for (const s of [16, 32, 48, 128]) out(`browser-extension/icons/icon-${s}.png`, await png(s))
out('docs/brand/mark.svg', `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">${glyph(mark(), IVORY)}</svg>\n`)
out('docs/brand/icon.svg', tile(512) + '\n')
