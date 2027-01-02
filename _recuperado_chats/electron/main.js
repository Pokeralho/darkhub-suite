# --- lines from 1420 ---
ipcMain.handle('library:discover', async () => {
  const discovered = [];

  try {
    const steamPaths = [
      'C:\\Program Files (x86)\\Steam\\steamapps\\common',
      'C:\\Program Files\\Steam\\steamapps\\common',
      path.join(os.homedir(), 'Steam', 'steamapps', 'common'),
    ];
    const vdfPaths = [
      'C:\\Program Files (x86)\\Steam\\steamapps\\libraryfolders.vdf',
      'C:\\Program Files\\Steam\\steamapps\\libraryfolders.vdf',
    ];
    for (const vdf of vdfPaths) {
      try {
        const content = await fs.readFile(vdf, 'utf8');
        const matches = [...content.matchAll(/"path"\s+"([^"]+)"/g)];
        for (const m of matches) {
          steamPaths.push(path.join(m[1], 'steamapps', 'common'));
        }
      } catch {}
    }
    for (const steamDir of steamPaths) {
      try {
        const entries = await fs.readdir(steamDir, { withFileTypes: true });
        for (const entry of entries) {
          if (!entry.isDirectory()) continue;
          const gameDir = path.join(steamDir, entry.name);
          const bestExe = await scanDirectoryForBestExe(gameDir);
          if (bestExe) {
            discovered.push({ platform: 'Steam', name: entry.name, exePath: bestExe, workingDir: path.dirname(bestExe) });
          }
        }
      } catch {}
    }
  } catch {}

  // ── 2. Epic Games ─────────────────────────────────────────────────────────
  try {
    const epicManifestDir = path.join(process.env['ProgramData'] || 'C:\\ProgramData', 'Epic', 'EpicGamesLauncher', 'Data', 'Manifests');
    const manifests = (await fs.readdir(epicManifestDir)).filter(f => f.endsWith('.item'));
    for (const manifest of manifests) {
      try {
        const data = JSON.parse(await fs.readFile(path.join(epicManifestDir, manifest), 'utf8'));
        if (data.InstallLocation && data.LaunchExecutable) {
          discovered.push({ platform: 'Epic Games', name: data.DisplayName || data.AppName, exePath: path.join(data.InstallLocation, data.LaunchExecutable), workingDir: data.InstallLocation });
        }
      } catch {}
    }
  } catch {}

  // ── 3. GOG Galaxy ─────────────────────────────────────────────────────────
  try {
    const gogDirs = ['C:\\Program Files (x86)\\GOG Galaxy\\Games', 'C:\\GOG Games'];
    for (const dir of gogDirs) {
      try {
        const entries = await fs.readdir(dir, { withFileTypes: true });
        for (const entry of entries) {
          if (!entry.isDirectory()) continue;
          const gameDir = path.join(dir, entry.name);
# --- lines from 1776 ---
})

// Lightweight live host stats for the DarkOS Center (process/service counts + CPU/RAM). One cheap
// PowerShell call per request; the renderer polls only while its page is visible (footprint rule).
ipcMain.handle('system:getLiveStats', async () => {
  if (process.platform !== 'win32') return { ok: false, error: 'Disponível apenas no Windows.' }
# --- lines from 1916 ---
  return getOverlayStatus()
})

// Concede acesso a arquivos que o usuário arrastou (drag-and-drop) para a
// janela do app — o drop em si é um sinal explícito de intenção do
// usuário, equivalente a selecioná-los via diálogo nativo, mas o evento
// de drop do navegador não passa por dialog:selectFiles (que é quem
// normalmente chama grantFilePath). Sem este handler, o grant system
// bloquearia conversões de arquivos arrastados na tela do FileConverter.
ipcMain.handle('dialog:grantDroppedFiles', async (_event, filePaths) => {
  if (!Array.isArray(filePaths)) return { ok: false, error: 'Invalid file list' }
  const granted = []
  for (const p of filePaths.slice(0, 200)) {
    if (typeof p !== 'string' || !p.trim() || !path.isAbsolute(p)) continue
    try {
      if (!fsRaw.statSync(p).isFile()) continue
    } catch { continue }
    grantFilePath(p)
    granted.push(p)
  }
  return { ok: true, granted }
})

ipcMain.handle('dialog:selectFiles', async (_event, options) => {
# --- lines from 2788 ---
})

const VAULT_VERSION = 1
const vaultFilePath = () => path.join(app.getPath('userData'), 'vault.dhv')

let vaultUnlocked = false
let vaultKey = null
let vaultData = null
let vaultAutoLockMinutes = 10
let vaultLockTimer = null
# --- lines from 2960 ---
  lockVault()
  return { ok: true }
})

ipcMain.handle('vault:list', async () => {
  await ensureUnlocked()
  return {
    ok: true,
    entries: (vaultData.entries ?? []).map((e) => ({
      id: e.id,
      site: e.site,
      username: e.username,
      notes: e.notes ?? '',
      createdAt: e.createdAt,
      updatedAt: e.updatedAt
    }))
  }
})

ipcMain.handle('vault:add', async (_event, payload) => {
  await ensureUnlocked()
  const site = String(payload?.site ?? '').trim()
  const username = String(payload?.username ?? '').trim()
  const password = String(payload?.password ?? '')
  const notes = String(payload?.notes ?? '')
  if (!site || !username || !password) return { ok: false, error: 'Missing fields' }

  const entry = {
    id: crypto.randomUUID(),
    site,
    username,
    password,
    notes,
    createdAt: Date.now(),
    updatedAt: Date.now()
  }

  vaultData.entries = [...(vaultData.entries ?? []), entry]
  await persistVaultData()
  return { ok: true, id: entry.id }
})

ipcMain.handle('vault:update', async (_event, payload) => {
  await ensureUnlocked()
  const id = String(payload?.id ?? '')
  if (!id) return { ok: false, error: 'Missing id' }
  const entries = vaultData.entries ?? []
  const idx = entries.findIndex((e) => e.id === id)
  if (idx === -1) return { ok: false, error: 'Not found' }

  const current = entries[idx]
  const next = {
    ...current,
    site: payload?.site != null ? String(payload.site).trim() : current.site,
    username: payload?.username != null ? String(payload.username).trim() : current.username,
    password: payload?.password != null ? String(payload.password) : current.password,
    notes: payload?.notes != null ? String(payload.notes) : current.notes,
    updatedAt: Date.now()
  }

  vaultData.entries = [...entries.slice(0, idx), next, ...entries.slice(idx + 1)]
  await persistVaultData()
  return { ok: true }
})

ipcMain.handle('vault:remove', async (_event, payload) => {
  await ensureUnlocked()
  const id = String(payload?.id ?? '')
  if (!id) return { ok: false, error: 'Missing id' }
  vaultData.entries = (vaultData.entries ?? []).filter((e) => e.id !== id)
  await persistVaultData()
  return { ok: true }
})

ipcMain.handle('vault:reveal', async (_event, payload) => {
  await ensureUnlocked()
  const id = String(payload?.id ?? '')
  const entry = (vaultData.entries ?? []).find((e) => e.id === id)
  if (!entry) return { ok: false, error: 'Not found' }
  return { ok: true, password: entry.password }
})

ipcMain.handle('vault:copyPassword', async (_event, payload) => {
  await ensureUnlocked()
  const id = String(payload?.id ?? '')
  const entry = (vaultData.entries ?? []).find((e) => e.id === id)
  if (!entry) return { ok: false, error: 'Not found' }
  const copied = String(entry.password ?? '')
  clipboard.writeText(copied)
  setTimeout(() => {
    try { if (clipboard.readText() === copied) clipboard.clear() } catch {}
  }, 20000).unref?.()
  return { ok: true }
})

ipcMain.handle('vault:changeMasterPassword', async (_event, payload) => {
  await ensureUnlocked()
  const newPassword = payload?.newMasterPassword
  const currentPassword = payload?.currentMasterPassword
  if (typeof newPassword !== 'string' || newPassword.length < 8) return { ok: false, error: 'Invalid master password' }
  if (typeof currentPassword !== 'string' || !currentPassword) return { ok: false, error: 'Current master password required' }

  const file = await readVaultFile()
  try {
    await unwrapVaultKeyWithPassword(file?.wrappers?.master, currentPassword)
  } catch {
    return { ok: false, error: 'Current master password is incorrect' }
  }
  const masterWrapper = await wrapVaultKeyWithPassword(vaultKey, newPassword, buildKdf())
  const next = {
    ...file,
    wrappers: {
      ...(file.wrappers ?? {}),
      master: masterWrapper
    }
  }
  await writeVaultFile(next)
  touchVault()
  return { ok: true }
})

ipcMain.handle('vault:regenerateRecoveryWords', async () => {
  await ensureUnlocked()
  const file = await readVaultFile()
  const recoveryWords = generateRecoveryWords(undefined, 16)
  const recoveryPassword = derivePasswordFromRecoveryWords(recoveryWords.join(' '))
  const recoveryWrapper = await wrapVaultKeyWithPassword(vaultKey, recoveryPassword, buildKdf())
  const next = {
    ...file,
    wrappers: {
      ...(file.wrappers ?? {}),
      recovery: recoveryWrapper
    }
  }
  await writeVaultFile(next)
  touchVault()
  return { ok: true, recoveryWords, recoveryPassword }
})

ipcMain.handle('vault:export', async (_event, payload) => {
  const targetPath = payload?.targetPath
  if (typeof targetPath !== 'string' || !targetPath) return { ok: false, error: 'Invalid targetPath' }
  if (!(await vaultFileExists())) return { ok: false, error: 'Vault not initialized' }
  if (!hasFileAccessGrant(targetPath)) return { ok: false, error: 'Destination was not chosen through the save dialog' }
  await fs.copyFile(vaultFilePath(), targetPath)
  return { ok: true }
})

ipcMain.handle('vault:import', async (_event, payload) => {
  const sourcePath = payload?.sourcePath
  if (typeof sourcePath !== 'string' || !sourcePath) return { ok: false, error: 'Invalid sourcePath' }
  if (!hasFileAccessGrant(sourcePath)) return { ok: false, error: 'Source was not chosen through the file dialog' }
  try {
    const candidate = JSON.parse(await fs.readFile(sourcePath, 'utf8'))
    if (candidate?.version !== VAULT_VERSION || !candidate?.wrappers?.master || !candidate?.data) {
      return { ok: false, error: 'Invalid vault file' }
    }
  } catch {
    return { ok: false, error: 'Invalid vault file' }
  }
  await fs.copyFile(sourcePath, vaultFilePath())
  lockVault()
  return { ok: true }
})

ipcMain.handle('security:scanMalware', async () => {
  try {
    const processes = await si.processes()
    const suspicious = []

    const safeRegex = /c:\\windows\\|\/usr\/bin\/|\/bin\/|\/sbin\/|\/system\/library\/|\/usr\/sbin\//i

    for (const p of processes.list) {
      if (!p.path) continue

      const isSafeLoc = safeRegex.test(p.path)

      let score = 0
      let reason = []

# --- lines from 3572 ---
  }
  const runDeferredStartup = async () => {
    let liveServices = { latencyGuardian: true, overlay: true, autoClicker: true }

    try {
      log.info('[startup-bg] loading app config')
      await loadRuntimeConfig()

      const { loadConfig: loadPersistedConfig } = await import('./configManager.js')
      const config = await loadPersistedConfig()
      if (config.liveServices) {
        liveServices = config.liveServices
      }
    } catch (err) {
      log.warn('[startup-bg] app config failed:', err?.message ?? String(err))
    }

    if (liveServices.autoClicker !== false) {
      try {
        autoClicker.load()
        autoClicker.arm()
      } catch (err) {
        log.warn('[startup-bg] autoclicker init failed:', err?.message ?? String(err))
      }
    }
# --- lines from 3999 ---

    // Earlier versions kept a hidden hardware fingerprint; remove what they left behind.
    fs.rm('C:\ProgramData\DarkHub\m.dat', { force: true }).catch(() => {})
    runCommand('reg.exe', ['delete', 'HKCU\Software\DarkHub\MM', '/f'], { timeoutMs: 8000 }).catch(() => {})
