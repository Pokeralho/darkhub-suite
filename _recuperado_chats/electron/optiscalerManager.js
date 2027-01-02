import path from 'node:path'
import os from 'node:os'
import fsRaw from 'node:fs'
import { fileURLToPath } from 'node:url'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import {
  encodePowerShellScript as encodePowerShellScriptShared,
  powerShellArgsForEncodedScript,
  runCommand,
  parseJsonOutput
} from './services/PowerShellRunner.js'

const fs = fsRaw.promises
const execFileAsync = promisify(execFile)

const RELEASE_FOLDER_NAME = 'Optiscaler_0.9.1-final.20260427._DSB'
const SUPPORTED_LOADERS = ['dxgi.dll', 'winmm.dll', 'version.dll', 'dbghelp.dll', 'd3d12.dll', 'wininet.dll', 'winhttp.dll', 'OptiScaler.asi']
const ROOT_EXCLUDES = new Set([
  'OptiScaler.dll',
  'setup_windows.bat',
  'setup_linux.sh',
  '!! README_EXTRACT ALL FILES TO GAME FOLDER !!.txt'
])
const LEGACY_CONFLICTS = ['nvapi64.dll', 'nvngx.dll', 'OptiScaler.dll', 'OptiScaler.asi', 'Remove OptiScaler.bat']
const MANIFEST_FILE = 'DarkHubOptiScaler.json'

function nowStamp() {
  const d = new Date()
  const pad = (n) => String(n).padStart(2, '0')
  return `${d.getFullYear()}${pad(d.getMonth() + 1)}${pad(d.getDate())}-${pad(d.getHours())}${pad(d.getMinutes())}${pad(d.getSeconds())}`
}

async function getSourceVersion(app) {
  try {
    const dir = resolveReleaseDir(app);
    const verFile = path.join(dir, 'version.txt');
    if (await exists(verFile)) {
      const v = (await fs.readFile(verFile, 'utf8')).trim();
      if (v) return v;
    }
  } catch {}
  return RELEASE_FOLDER_NAME.replace(/^Optiscaler_/i, ''); // Fallback
}

function resolveReleaseDir(app) {
  if (app.isPackaged) return path.join(process.resourcesPath, RELEASE_FOLDER_NAME)
  return path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', RELEASE_FOLDER_NAME)
}

function normalizeWinPath(value) {
  return path.resolve(String(value ?? '').trim())
}

async function exists(targetPath) {
  try {
    await fs.access(targetPath)
    return true
  } catch {
    return false
  }
}

async function readJsonIfExists(filePath) {
  try {
    return JSON.parse(await fs.readFile(filePath, 'utf8'))
  } catch {
    return null
  }
}

/**
 * Wrapper local que delega para as primitivas compartilhadas
 * (electron/services/PowerShellRunner.js: encodePowerShellScript,
 * powerShellArgsForEncodedScript, runCommand, parseJsonOutput), mantendo a
 * mesma assinatura usada pelos 3 chamadores deste arquivo:
 * (script, args, timeout) -> objeto JSON parseado ou null em qualquer
 * falha. Antes esta era uma implementação paralela via execFileAsync que
 * engolia todo erro silenciosamente (sem propagar stderr) — mantido o
 * mesmo comportamento de "retorna null em erro" para não alterar o
 * contrato com os chamadores, mas agora reutilizando o encoding/parsing
 * centralizados em vez de duplicá-los localmente.
 *
 * `args` (usado por getFileVersionInfo, que passa [filePath]) são
 * argumentos posicionais do PowerShell acessíveis como $args dentro do
 * script — preservado via powerShellArgsForEncodedScript + args extras no
 * array de argumentos do processo.
 */
async function runPowerShellJson(script, args = [], timeout = 8000) {
  if (process.platform !== 'win32') return null
  try {
    const encoded = encodePowerShellScriptShared(script)
    const psArgs = [...powerShellArgsForEncodedScript(encoded), ...args]
    const { code, stdout } = await runCommand('powershell.exe', psArgs, {
      timeoutMs: timeout,
      trim: true,
      maxBuffer: 1024 * 1024
    })
    if (code !== 0) return null
    return stdout ? parseJsonOutput(stdout, null) : null

# --- chunk ---

  }
  backups.sort((a, b) => b.id.localeCompare(a.id))
  return { ok: true, backups }
}

export function registerOptiScalerIPC({ app, ipcMain, getLibraryStore }) {
  ipcMain.handle('optiscaler:analyze', async (_event, payload) => {
    try {
      return await buildAnalysis(app, payload)
    } catch (err) {
      return { ok: false, error: err?.message ?? String(err) }
    }
  })

  ipcMain.handle('optiscaler:apply', async (_event, payload) => {
    try {
      return await applyOptiScaler(app, getLibraryStore, payload)
    } catch (err) {
      return { ok: false, error: err?.message ?? String(err) }
    }
  })

  ipcMain.handle('optiscaler:listBackups', async (_event, payload) => {
    try {
      return await listBackups(payload)
    } catch (err) {
      return { ok: false, error: err?.message ?? String(err) }
    }
  })

  ipcMain.handle('optiscaler:checkUpdate', async () => {
    try {
      const https = await import('https');
      return await new Promise((resolve) => {
        const req = https.get('https://api.github.com/repos/optiscaler/OptiScaler/releases/latest', {
          headers: { 'User-Agent': 'DarkHub' }
        }, (res) => {
          let data = '';
          res.on('data', chunk => data += chunk);
          res.on('end', async () => {
            if (res.statusCode !== 200) {
              return resolve({ ok: false, error: 'Erro GitHub API: ' + res.statusCode });
            }
            try {
              const json = JSON.parse(data);
              const version = json.tag_name || json.name;
              const current = await getSourceVersion(app);
              
              // Find zip or 7z asset
              const asset = json.assets?.find(a => a.name.match(/\.(zip|7z)$/i));
              if (!asset) return resolve({ ok: false, error: 'Nenhum ZIP/7Z encontrado no release.' });
              
              resolve({ 
                ok: true, 
                hasUpdate: version !== current, 
                latestVersion: version, 
                currentVersion: current,
                downloadUrl: asset.browser_download_url
              });
            } catch (e) {
              resolve({ ok: false, error: 'Erro de Parse JSON' });
            }
          });
        });
        req.on('error', err => resolve({ ok: false, error: err.message }));
      });
    } catch (err) {
      return { ok: false, error: err?.message ?? String(err) }
    }
  })

  ipcMain.handle('optiscaler:downloadUpdate', async (_event, payload) => {
    try {
      const downloadUrl = payload?.url || payload;
      const targetVersion = payload?.version || '';
      const https = await import('https');
      const os = await import('os');
      const fsRaw = await import('fs');
      
      const ext = downloadUrl.toLowerCase().endsWith('.7z') ? '.7z' : '.zip';
      const targetZip = path.join(os.tmpdir(), 'OptiScaler-Update' + ext);
      const destDir = resolveReleaseDir(app);
      
      const file = fsRaw.createWriteStream(targetZip);
      
      return await new Promise((resolve) => {
        https.get(downloadUrl, { headers: { 'User-Agent': 'DarkHub' } }, (res) => {
          if (res.statusCode === 301 || res.statusCode === 302) {
            // Handle redirect
            https.get(res.headers.location, { headers: { 'User-Agent': 'DarkHub' } }, (redirectRes) => {
              redirectRes.pipe(file);
              redirectRes.on('end', () => finishDownload());
            });
            return;
          }
          res.pipe(file);
          res.on('end', () => finishDownload());
        }).on('error', (err) => resolve({ ok: false, error: err.message }));

        function finishDownload() {
          file.close(async () => {
            try {
              await fs.mkdir(destDir, { recursive: true });
              
              if (ext === '.7z') {
                const szaPath = app.isPackaged 
                  ? path.join(process.resourcesPath, 'PGE Portable', 'resources', 'Tools', '_7z', '7za.exe')
                  : path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', 'PGE Portable', 'resources', 'Tools', '_7z', '7za.exe');
                
                await execFileAsync(szaPath, ['x', targetZip, '-o' + destDir, '-y'], { windowsHide: true });
              } else {
                const script = `
                  $ErrorActionPreference = 'Stop'
                  Expand-Archive -Path "${targetZip}" -DestinationPath "${destDir}" -Force
                `;
                await runPowerShellJson(script);
              }
              
              // Validação de Integridade (Rollback se falhar)
              const files = await fs.readdir(destDir, { recursive: true });
              const hasDll = files.some(f => {
                const name = path.basename(f).toLowerCase();
                return name === 'optiscaler.dll' || name === 'nvngx.dll';
              });
              
              if (!hasDll) {
                fsRaw.unlink(targetZip, () => {});
                return resolve({ ok: false, error: 'Atualização falhou: DLL principal não encontrada no pacote extraído. (Possível arquivo corrompido)' });
              }
              
              if (targetVersion) {
                await fs.writeFile(path.join(destDir, 'version.txt'), targetVersion, 'utf8');
              }
              
              fsRaw.unlink(targetZip, () => {});
              resolve({ ok: true });
            } catch(e) {
              fsRaw.unlink(targetZip, () => {});
              resolve({ ok: false, error: 'Falha ao extrair: ' + e.message });
            }
          });
        }
      });
    } catch (err) {
      return { ok: false, error: err?.message ?? String(err) }
    }
  })
}


# --- chunk ---


  ipcMain.handle('optiscaler:downloadUpdate', async (_event, payload) => {
    try {
      const downloadUrl = payload?.url || payload;
      const targetVersion = payload?.version || '';
      const https = await import('https');
      const os = await import('os');
      const fsRaw = await import('fs');
      
      const ext = downloadUrl.toLowerCase().endsWith('.7z') ? '.7z' : '.zip';
      const targetZip = path.join(os.tmpdir(), 'OptiScaler-Update' + ext);
      const destDir = resolveReleaseDir(app);
      
      const file = fsRaw.createWriteStream(targetZip);
      
      return await new Promise((resolve) => {
        https.get(downloadUrl, { headers: { 'User-Agent': 'DarkHub' } }, (res) => {
          if (res.statusCode === 301 || res.statusCode === 302) {
            // Handle redirect
            https.get(res.headers.location, { headers: { 'User-Agent': 'DarkHub' } }, (redirectRes) => {
              redirectRes.pipe(file);
              redirectRes.on('end', () => finishDownload());
            });
            return;
          }
          res.pipe(file);
          res.on('end', () => finishDownload());
        }).on('error', (err) => resolve({ ok: false, error: err.message }));

        function finishDownload() {
          file.close(async () => {
            try {
              await fs.mkdir(destDir, { recursive: true });
              
              if (ext === '.7z') {
                const szaPath = app.isPackaged 
                  ? path.join(process.resourcesPath, 'PGE Portable', 'resources', 'Tools', '_7z', '7za.exe')
                  : path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', 'PGE Portable', 'resources', 'Tools', '_7z', '7za.exe');
                
                await execFileAsync(szaPath, ['x', targetZip, '-o' + destDir, '-y'], { windowsHide: true });
              } else {
                const script = `
                  $ErrorActionPreference = 'Stop'
                  Expand-Archive -Path "${targetZip}" -DestinationPath "${destDir}" -Force
                `;
                await runPowerShellJson(script);
              }
              
              // Validação de Integridade (Rollback se falhar)
              const files = await fs.readdir(destDir, { recursive: true });
              const hasDll = files.some(f => {
                const name = path.basename(f).toLowerCase();
                return name === 'optiscaler.dll' || name === 'nvngx.dll';
              });
              
              if (!hasDll) {
                fsRaw.unlink(targetZip, () => {});
                return resolve({ ok: false, error: 'Atualização falhou: DLL principal não encontrada no pacote extraído. (Possível arquivo corrompido)' });
              }
              
              if (targetVersion) {
                await fs.writeFile(path.join(destDir, 'version.txt'), targetVersion, 'utf8');
              }
              
              fsRaw.unlink(targetZip, () => {});
              resolve({ ok: true });
            } catch(e) {
              fsRaw.unlink(targetZip, () => {});
              resolve({ ok: false, error: 'Falha ao extrair: ' + e.message });
            }
          });
        }
      });
    } catch (err) {
      return { ok: false, error: err?.message ?? String(err) }
    }
  })
}


# --- chunk ---

            const fileStream = fsRaw.createWriteStream(dest);
            res.pipe(fileStream);
            fileStream.on('finish', () => {
              fileStream.close(() => resolve());
            });
            fileStream.on('error', (err) => {
              fsRaw.unlink(dest, () => {});
              reject(err);
            });
          });
          req.on('error', reject);
        });
      };

      await downloadFileWithRedirects(downloadUrl, targetZip);
      await fs.mkdir(destDir, { recursive: true });

      // Estratégia de extração multi-nível (tar.exe nativo do Windows / 7za / Expand-Archive)
      let extracted = false;
      
      // 1. Tentar tar.exe (nativo no Windows 10/11, suporta 7z, zip, tar)
      try {
        await execFileAsync('tar.exe', ['-xf', targetZip, '-C', destDir], { windowsHide: true });
        extracted = true;
      } catch {}

      // 2. Se falhar e for .zip, tentar Expand-Archive do PowerShell
      if (!extracted && ext === '.zip') {
        try {
          const script = `Expand-Archive -Path "${targetZip}" -DestinationPath "${destDir}" -Force`;
          await runPowerShellJson(script);
          extracted = true;
        } catch {}
      }

      // Validação de Integridade (Rollback se falhar)
      const files = await fs.readdir(destDir, { recursive: true });
      const hasDll = files.some(f => {
        const name = path.basename(f).toLowerCase();
        return name === 'optiscaler.dll' || name === 'nvngx.dll' || name === 'dxgi.dll';
      });

      fsRaw.unlink(targetZip, () => {});

      if (!hasDll) {
        return { ok: false, error: 'Atualização falhou: DLL principal não encontrada no pacote extraído.' };
      }

      if (targetVersion) {
        await fs.writeFile(path.join(destDir, 'version.txt'), targetVersion, 'utf8');
      }

      return { ok: true };
    } catch (err) {

# --- chunk ---

  const pad = (n) => String(n).padStart(2, '0')
  return `${d.getFullYear()}${pad(d.getMonth() + 1)}${pad(d.getDate())}-${pad(d.getHours())}${pad(d.getMinutes())}${pad(d.getSeconds())}`
}

async function getSourceVersion(app) {
  try {
    const dir = resolveReleaseDir(app);
    const verFile = path.join(dir, 'version.txt');
    if (await exists(verFile)) {
      const v = (await fs.readFile(verFile, 'utf8')).trim();
      if (v) return v;
    }
  } catch {}
  return RELEASE_FOLDER_NAME.replace(/^Optiscaler_/i, ''); // Fallback
}

function resolveReleaseDir(app) {
  if (app.isPackaged) return path.join(process.resourcesPath, RELEASE_FOLDER_NAME)
  return path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..', RELEASE_FOLDER_NAME)
}

function normalizeWinPath(value) {
  return path.resolve(String(value ?? '').trim())
}

async function exists(targetPath) {
  try {
    await fs.access(targetPath)
    return true
  } catch {
    return false

# --- chunk ---

  if (process.platform !== 'win32') return { ok: false, error: 'OptiScaler Manager so e suportado no Windows.' }

  const { game, gameId, exePath, workingDir } = getExePayload(payload)
  if (!exePath || !exePath.toLowerCase().endsWith('.exe')) return { ok: false, error: 'Selecione um executavel .exe valido.' }
  if (!(await exists(exePath))) return { ok: false, error: `Executavel nao encontrado: ${exePath}` }

  const releaseDir = resolveReleaseDir(app)
  const sourceOk = (await exists(path.join(releaseDir, 'OptiScaler.dll'))) && (await exists(path.join(releaseDir, 'OptiScaler.ini')))
  const initialDir = normalizeWinPath(payload?.targetDir || workingDir || path.dirname(exePath))
  let targetDir = initialDir
  let targetExePath = exePath
  let unrealCandidates = []
  let notes = []

  if (await exists(path.join(initialDir, 'Engine'))) {
    unrealCandidates = await findUnrealExecutableCandidates(initialDir)
    if (!payload?.targetDir && unrealCandidates[0]) {
      targetDir = unrealCandidates[0].workingDir
      targetExePath = unrealCandidates[0].exePath
      notes.push('Unreal Engine detectado: usando Binaries\\Win64/WinGDK do executavel shipping.')
    } else {
      notes.push('Pasta Engine detectada. Em jogos Unreal, prefira o executavel *-Win64-Shipping.exe em Binaries\\Win64.')
    }
  }

  const files = await walkFiles(targetDir, { maxDepth: 4, maxFiles: 6000 })
  const detected = detectUpscaleFiles(files)
  const installed = await detectInstalledLoaders(targetDir)
  const gpu = await getGpuInfo()
  const autoLoader = chooseLoader({ targetDir, installed, detected, exePath: targetExePath })
  const preferredLoader = normalizeChoice(payload?.loader, ['auto', ...SUPPORTED_LOADERS.map((x) => x.toLowerCase())], 'auto')