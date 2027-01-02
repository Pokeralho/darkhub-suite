import fsRaw from 'node:fs'
import https from 'node:https'
import path from 'node:path'
import crypto from 'node:crypto'
import { spawn } from 'node:child_process'

const fs = fsRaw.promises

function platformAssetName(platform) {
  if (platform === 'win32') return 'yt-dlp.exe'
  if (platform === 'darwin') return 'yt-dlp_macos'
  return 'yt-dlp_linux'
}

function downloadWithRedirects(url, destPath, { maxRedirects = 5 } = {}) {
  return new Promise((resolve, reject) => {
    const req = https.get(url, { headers: { 'User-Agent': 'DarkHub' } }, (res) => {
      const code = res.statusCode || 0
      if (code >= 300 && code < 400 && res.headers.location && maxRedirects > 0) {
        res.resume()
        return resolve(downloadWithRedirects(res.headers.location, destPath, { maxRedirects: maxRedirects - 1 }))
      }
      if (code !== 200) {
        res.resume()
        return reject(new Error(`Download failed (${code})`))
      }
      const file = fsRaw.createWriteStream(destPath)
      res.pipe(file)
      file.on('finish', () => file.close(() => resolve()))
      file.on('error', (err) => reject(err))
    })
    req.on('error', (err) => reject(err))
  })
}

// Baixa um recurso HTTPS inteiro para memória (usado para o arquivo de
// checksums, que é pequeno — texto simples, não o binário).
function downloadTextWithRedirects(url, { maxRedirects = 5 } = {}) {
  return new Promise((resolve, reject) => {
    const req = https.get(url, { headers: { 'User-Agent': 'DarkHub' } }, (res) => {
      const code = res.statusCode || 0
      if (code >= 300 && code < 400 && res.headers.location && maxRedirects > 0) {
        res.resume()
        return resolve(downloadTextWithRedirects(res.headers.location, { maxRedirects: maxRedirects - 1 }))
      }
      if (code !== 200) {
        res.resume()
        return reject(new Error(`Download failed (${code})`))
      }
      let data = ''
      res.setEncoding('utf8')
      res.on('data', (chunk) => { data += chunk })
      res.on('end', () => resolve(data))
    })
    req.on('error', (err) => reject(err))
  })
}

async function sha256File(filePath) {
  return new Promise((resolve, reject) => {
    const hash = crypto.createHash('sha256')
    const stream = fsRaw.createReadStream(filePath)
    stream.on('data', (chunk) => hash.update(chunk))
    stream.on('error', reject)
    stream.on('end', () => resolve(hash.digest('hex')))
  })
}

// Publicado pelo próprio projeto yt-dlp em toda release, no formato
// "sha256sum" clássico: "<hash>  <nome-do-arquivo>" por linha.
const YTDLP_CHECKSUMS_URL = 'https://github.com/yt-dlp/yt-dlp/releases/latest/download/SHA2-256SUMS'

async function fetchExpectedChecksum(assetName) {
  const text = await downloadTextWithRedirects(YTDLP_CHECKSUMS_URL)
  for (const line of text.split(/\r?\n/)) {
    const trimmed = line.trim()
    if (!trimmed) continue
    // Formato: "<hash>  <arquivo>" (dois espaços) ou "<hash> *<arquivo>"
    const match = trimmed.match(/^([a-fA-F0-9]{64})\s+\*?(.+)$/)
    if (match && match[2].trim() === assetName) {
      return match[1].toLowerCase()
    }
  }
  return null
}

export async function ensureYtDlp(toolsDir, platform) {
  const asset = platformAssetName(platform)
  const dest = path.join(toolsDir, asset)
  try {
    await fs.access(dest)
    return dest
  } catch {}

  await fs.mkdir(toolsDir, { recursive: true })
  const url = `https://github.com/yt-dlp/yt-dlp/releases/latest/download/${asset}`
  const tmpDest = `${dest}.download`
  await downloadWithRedirects(url, tmpDest)

  // Verificação de integridade: compara o SHA-256 do binário baixado com o
  // checksum publicado pelo próprio projeto yt-dlp na mesma release. Sem
  // isso, um MITM ou comprometimento do CDN/GitHub resultaria na execução
  // de um binário arbitrário sem qualquer detecção.
  try {
    const expected = await fetchExpectedChecksum(asset)
    if (expected) {
      const actual = await sha256File(tmpDest)
      if (actual.toLowerCase() !== expected) {
        await fs.unlink(tmpDest).catch(() => {})
        throw new Error(`Verificação de integridade do yt-dlp falhou (checksum não corresponde). Download abortado por segurança.`)
      }
    } else {
      // Se o arquivo de checksums não listar este asset (ex: mudança de
      // nome/formato futura), não bloqueamos o uso — apenas seguimos sem
      // a verificação extra, mantendo compatibilidade.
    }
  } catch (err) {
    // Erro de rede ao buscar o checksum (não uma falha de verificação em
    // si) não deve impedir o uso do downloader — apenas a falha de
    // verificação (checksum não corresponde) deve.