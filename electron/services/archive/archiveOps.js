// Compress/extract for the File Converter with the bsdtar that ships with Windows. The IPC layer checks file grants;
// this module decides the tar arguments, reports one result per archive and never leaves a half-written output.
import fs from 'node:fs/promises'
import path from 'node:path'

const TIMEOUT_MS = 10 * 60 * 1000
const samePath = (a, b) => path.resolve(a).toLowerCase() === path.resolve(b).toLowerCase()
const exists = (p) => fs.access(p).then(() => true, () => false)
/** "./" keeps a file called "-x..." or "@other.tar" a plain file name for bsdtar. */
const plainName = (n) => (/^[-@]/.test(n) ? `./${n}` : n)

/** Deepest folder that contains every path, or null when they are on different drives. Pure. */
export function commonDir(files) {
  let dir = path.dirname(path.resolve(files[0]))
  for (const f of files) {
    for (;;) {
      const rel = path.relative(dir, path.resolve(f))
      if (rel && rel !== '..' && !rel.startsWith(`..${path.sep}`) && !path.isAbsolute(rel)) break
      const up = path.dirname(dir)
      if (up === dir) return null
      dir = up
    }
  }
  return dir
}

/**
 * tar operands ("-C dir name...") for files that may come from different folders. Two files with the same name keep
 * their folders inside the archive, because flat names would overwrite each other on extraction. Pure.
 */
export function compressOperands(inputFiles) {
  const files = inputFiles.filter((f, i) => inputFiles.findIndex((x) => samePath(x, f)) === i)
  const names = files.map((f) => path.basename(f).toLowerCase())
  if (new Set(names).size !== names.length) {
    const base = commonDir(files)
    if (!base) {
      const dup = path.basename(files[names.findIndex((n, i) => names.indexOf(n) !== i)])
      throw new Error(`Há dois arquivos chamados "${dup}" em unidades diferentes. Compacte-os separadamente.`)
    }
    return ['-C', base, ...files.map((f) => plainName(path.relative(base, path.resolve(f)).split(path.sep).join('/')))]
  }
  const byDir = new Map()
  for (const f of files) {
    const dir = path.dirname(path.resolve(f))
    if (!byDir.has(dir)) byDir.set(dir, [])
    byDir.get(dir).push(plainName(path.basename(f)))
  }
  return [...byDir].flatMap(([dir, list]) => ['-C', dir, ...list])
}

export function createArchiveOps({ run, tar }) {
  const runTar = async (args) => {
    const { code, stderr } = await run(tar, args, { timeoutMs: TIMEOUT_MS })
    if (code !== 0) throw new Error(stderr || `tar exited with code ${code}`)
  }

  async function compress(inputFiles, outputArchive) {
    const existed = await exists(outputArchive)
    try {
      await runTar(['-a', '-c', '-f', outputArchive, '--', ...compressOperands(inputFiles)])
      return { ok: true, outputArchive }
    } catch (err) {
      if (!existed) await fs.rm(outputArchive, { force: true }).catch(() => {})
      throw err
    }
  }

  /** One archive goes straight into extractDir; several get a folder each, so they cannot overwrite one another. */
  async function extract(inputFiles, extractDir) {
    const taken = new Set()
    const results = []
    for (const inputFile of inputFiles) {
      let outputFile = extractDir
      try {
        if (inputFiles.length > 1) {
          const base = path.basename(inputFile).replace(/\.(tar\.\w+|\w+)$/i, '') || 'archive'
          for (let i = 1; ; i++) {
            outputFile = path.join(extractDir, i === 1 ? base : `${base} (${i})`)
            if (!taken.has(outputFile.toLowerCase()) && !(await exists(outputFile))) break
          }
          taken.add(outputFile.toLowerCase())
        }
        await fs.mkdir(outputFile, { recursive: true })
        await runTar(['-x', '-f', inputFile, '-C', outputFile])
        results.push({ inputFile, outputFile, ok: true })
      } catch (err) {
        results.push({ inputFile, outputFile, ok: false, error: err?.message ?? String(err) })
      }
    }
    return { ok: results.every((r) => r.ok), extractDir, results }
  }

  return { compress, extract }
}
