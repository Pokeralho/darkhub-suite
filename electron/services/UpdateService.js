import { app, ipcMain } from 'electron';
import https from 'node:https';
import fs from 'node:fs';
import path from 'node:path';
import { spawn } from 'node:child_process';
import crypto from 'node:crypto';
import Logger from './LoggerService.js';
import { downloadToFile, assetSha256, GITHUB_HOSTS } from './SecureDownload.js';
import { createSecureStagingDir } from './secureStaging.js';
import { stageVerifiedInstaller, publishedSha512 } from './stageInstaller.js';

/** Asset names compared loosely: GitHub turns spaces into dots, latest.yml uses dashes ("DarkHub Setup 1.0.exe"). */
export const normalizeAssetName = (name) => String(name ?? '').toLowerCase().replace(/[\s._-]+/g, '-');
export const sameAssetName = (a, b) => Boolean(a) && Boolean(b) && normalizeAssetName(a) === normalizeAssetName(b);

/** The NSIS installer of a release: an .exe that is not the portable build (which ignores /S and would just run). */
export function pickInstallerAsset(assets) {
  const exes = (Array.isArray(assets) ? assets : []).filter((a) => /\.exe$/i.test(String(a?.name ?? '')) && !/blockmap/i.test(a.name));
  return exes.find((a) => /setup/i.test(a.name) && !/portable/i.test(a.name)) || exes.find((a) => !/portable/i.test(a.name)) || null;
}

/** SHA-256 of a file on disk, hex. Streamed: the installer is ~300 MB and must not be read whole on the main thread. */
export function sha256File(file) {
  return new Promise((resolve, reject) => {
    const hash = crypto.createHash('sha256');
    const rs = fs.createReadStream(file);
    rs.on('error', reject);
    rs.on('data', (chunk) => hash.update(chunk));
    rs.on('end', () => resolve(hash.digest('hex')));
  });
}

// An update offer older than this is checked again before downloading (a newer release may be out).
const STALE_CHECK_MS = 60 * 1000;

class UpdateService {
  constructor() {
    this._updater = null;
    this._mainWindow = null;
    this._state = 'idle';
    this._updateInfo = null;
    this._downloadedFilePath = null;
    this._checkDelayMs = 6000;
    this._checkTimer = null;
    this._registered = false;
    this._repoOwner = 'Pokeralho';
    this._repoName = 'darkhub-suite';
  }

  async init(mainWindow) {
    this._mainWindow = mainWindow;

    if (this._registered) return;
    this._registered = true;

    this._registerIPC();

    if (!app.isPackaged) {
      Logger.info('UpdateService', 'Development environment detected — updater armed with simulated test support.');

    }

    try {
      await this._setupUpdater();
      // the self-test screenshots every screen: an "update available" prompt on top of each one hides the page
      if (!(process.env.DARKHUB_SELFTEST && !app.isPackaged)) this._scheduleAutoCheck();
    } catch (err) {
      Logger.warn('UpdateService', `electron-updater setup notice, fallback engine is active: ${err?.message || err}`);
    }
  }

  async _setupUpdater() {
    try {
      const mod = await import('electron-updater');
      const updater = (mod.default ?? mod).autoUpdater;

      updater.autoDownload = false;
      // never: electron-updater would run the installer from its cache in %LOCALAPPDATA%, which the user can write.
      // installUpdate runs a verified copy kept where only Administrators can write (stageInstaller.js).
      updater.autoInstallOnAppQuit = false;
      updater.allowPrerelease = false;
      updater.setFeedURL({
        provider: 'github',
        owner: this._repoOwner,
        repo: this._repoName
      });

      updater.on('checking-for-update', () => {
        Logger.info('UpdateService', 'Checking for updates on GitHub...');
        this._setState('checking');
        this._emit({ type: 'checking', stage: 'checking' });
      });

      updater.on('update-available', (info) => {
        Logger.info('UpdateService', `Update available: v${info.version}`);
        this._setState('available');
        const assetName = info.files?.[0]?.url || `DarkHub-Setup-${info.version}.exe`;
        const downloadUrl = `https://github.com/${this._repoOwner}/${this._repoName}/releases/download/v${info.version}/${assetName}`;

        this._updateInfo = {
          version: info.version,
          releaseDate: info.releaseDate,
          releaseNotes: typeof info.releaseNotes === 'string' ? info.releaseNotes : (Array.isArray(info.releaseNotes) ? info.releaseNotes.map(n => n.note).join('\n') : null),
          downloadUrl: downloadUrl,
          assetName: assetName,
          githubUrl: `https://github.com/${this._repoOwner}/${this._repoName}/releases/tag/v${info.version}`
        };
        this._emit({
          type: 'available',
          stage: 'available',
          info: this._updateInfo
        });
      });

      updater.on('update-not-available', () => {
        Logger.info('UpdateService', 'App is up to date.');
        this._setState('idle');
        this._emit({ type: 'not-available', stage: 'idle', currentVersion: app.getVersion() });
      });

      updater.on('download-progress', (progress) => {
        const percent = Math.round(progress.percent ?? 0);
        this._setState('downloading');
        this._emit({
          type: 'progress',
          stage: 'downloading',
          percent,
          bytesPerSecond: Math.round(progress.bytesPerSecond ?? 0),
          transferred: progress.transferred ?? 0,
          total: progress.total ?? 0
        });
      });

      updater.on('update-downloaded', async (info) => {
        Logger.info('UpdateService', `Update downloaded successfully: v${info.version}`);
        this._setState('verifying');
        this._emit({ type: 'verifying', stage: 'verifying', percent: 100 });
        try {
          await this._stageElectronUpdaterDownload(info);
        } catch (e) {
          Logger.warn('UpdateService', `Could not stage the downloaded installer: ${e?.message ?? e}`);
          this._downloadedFilePath = null;
          this._setState('error');
          this._emit({ type: 'error', stage: 'error', message: `The downloaded installer could not be verified: ${e?.message ?? e}` });
          return;
        }
        this._setState('downloaded');
        this._emit({ type: 'downloaded', stage: 'downloaded', version: info.version });
      });

      updater.on('error', (err) => {
        const msg = err?.message ?? String(err);
        Logger.warn('UpdateService', `electron-updater notice: ${msg}`);
      });

      this._updater = updater;
    } catch (e) {
      Logger.warn('UpdateService', `Could not initialize electron-updater, using native fallback: ${e?.message ?? e}`);
    }
  }

  _scheduleAutoCheck() {
    if (this._checkTimer) clearTimeout(this._checkTimer);
    this._checkTimer = setTimeout(async () => {
      await this.checkForUpdates();
    }, this._checkDelayMs);
  }

  _setState(state) {
    this._state = state;
  }

  async checkForUpdates() {
    this._checkedAt = Date.now();
    this._setState('checking');
    this._emit({ type: 'checking', stage: 'checking' });

    if (this._updater && app.isPackaged) {
      try {
        const res = await this._updater.checkForUpdates();
        if (res?.updateInfo) {
          return { ok: true, version: res.updateInfo.version };
        }
      } catch (e) {
        Logger.info('UpdateService', `electron-updater check failed (${e?.message ?? e}), trying native GitHub release query...`);
      }
    }

    try {
      const release = await this._fetchLatestGitHubRelease();
      if (!release) {
        this._setState('idle');
        this._emit({ type: 'error', stage: 'error', message: 'Nao foi possivel consultar a versao mais recente.' });
        // 404 = no public release could be read: that is "could not check", never "up to date"
        return { ok: false, error: 'Nao foi possivel consultar a versao mais recente (nenhuma release publica encontrada).' };
      }

      const currentVer = app.getVersion().replace(/^v/, '');
      const latestVer = release.tag_name.replace(/^v/, '');

      if (this._isNewerVersion(latestVer, currentVer)) {
        this._setState('available');
        const asset = pickInstallerAsset(release.assets);

        this._updateInfo = {
          version: latestVer,
          releaseDate: release.published_at,
          releaseNotes: release.body || '',
          downloadUrl: asset?.browser_download_url || null,
          assetName: asset?.name || `DarkHub Setup ${latestVer}.exe`,
          assetSize: asset?.size || 0,
          sha256: assetSha256(asset),
          githubUrl: release.html_url
        };

        this._emit({
          type: 'available',
          stage: 'available',
          info: this._updateInfo
        });

        return { ok: true, updateAvailable: true, version: latestVer };
      } else {
        this._setState('idle');
        this._emit({ type: 'not-available', stage: 'idle', currentVersion: app.getVersion() });
        return { ok: true, updateAvailable: false, version: currentVer };
      }
    } catch (err) {
      this._setState('error');
      this._emit({ type: 'error', stage: 'error', message: err.message });
      return { ok: false, error: err.message };
    }
  }

  async downloadUpdate() {
    if (this._state === 'downloading' || this._state === 'verifying') {
      return { ok: false, error: 'Download already in progress.' };
    }
    if (this._state !== 'available' && !this._updateInfo) {
      return { ok: false, error: 'No update available for download.' };
    }

    // The offer may be stale: a newer release can appear between the check and the click (0.8.2 was installed
    // minutes after 0.8.3 went out). Check again before downloading so the newest version is the one installed.
    if (Date.now() - (this._checkedAt || 0) > STALE_CHECK_MS) {
      const before = this._updateInfo?.version;
      const fresh = await this.checkForUpdates();
      if (fresh?.ok && fresh.updateAvailable === false) return { ok: false, error: 'App is already up to date.' };
      if (fresh?.version && before && fresh.version !== before) Logger.info('UpdateService', `Newer release since the last check: v${before} -> v${fresh.version}`);
      if (this._state !== 'available') return { ok: false, error: fresh?.error || 'No update available for download.' };
    }

    this._setState('downloading');

    if (this._updater && app.isPackaged) {
      try {
        // electron-updater verifies the sha512 published in latest.yml before emitting update-downloaded.
        await this._updater.downloadUpdate();
        return { ok: true };
      } catch (e) {
        Logger.warn('UpdateService', `electron-updater download failed, falling back to direct stream: ${e?.message ?? e}`);
      }
    }

    const fail = (message) => {
      this._setState('error');
      this._emit({ type: 'error', stage: 'error', message });
      return { ok: false, error: message };
    };

    // The fallback installer is executed silently, so it must come from GitHub over HTTPS and match
    // the SHA-256 digest GitHub publishes for the release asset. Without a digest we refuse.
    const info = this._updateInfo;
    // An offer from electron-updater carries no SHA-256. It gets here when its download fails, as it always does in the
    // portable build, which has no app-update.yml.
    if (info?.downloadUrl && !info.sha256) info.sha256 = await this._publishedSha256(info);
    if (!info?.downloadUrl || !info?.sha256) {
      return fail('Integrity data (SHA-256) unavailable for this release. Download it manually from GitHub.');
    }

    // downloaded straight into a folder only Administrators can write: this elevated app runs it afterwards
    const safeName = path.basename(String(info.assetName || `DarkHub-Setup-${info.version}.exe`)).replace(/[<>:"|?*\u0000-\u001f]/g, '_');
    let destFile;
    try {
      const staging = await createSecureStagingDir(this._stagingOptions());
      destFile = staging.file(safeName);
    } catch (err) {
      return fail(err?.message ?? String(err));
    }
    this._downloadedFilePath = null;

    let lastTime = Date.now();
    let lastReceived = 0;
    try {
      await downloadToFile(info.downloadUrl, destFile, {
        allowedHosts: GITHUB_HOSTS,
        expectedSha256: info.sha256,
        timeoutMs: 60000,
        userAgent: 'DarkHub-Updater/' + app.getVersion(),
        onProgress: ({ transferred, total }) => {
          const now = Date.now();
          if (now - lastTime < 300) return;
          const totalBytes = total || info.assetSize || 0;
          this._emit({
            type: 'progress',
            stage: 'downloading',
            percent: totalBytes > 0 ? Math.min(Math.round((transferred / totalBytes) * 100), 99) : 50,
            bytesPerSecond: Math.round((transferred - lastReceived) / ((now - lastTime) / 1000)),
            transferred,
            total: totalBytes
          });
          lastTime = now;
          lastReceived = transferred;
        }
      });
    } catch (err) {
      return fail(err?.message ?? String(err));
    }

    Logger.info('UpdateService', 'Download complete. SHA-256 verified.');
    this._downloadedFilePath = destFile;
    this._downloadedSha256 = String(info.sha256).toLowerCase();
    // silent, and --force-run: the NSIS template reopens a silently installed app only with that flag
    this._installArgs = ['/S', '--updated', '--force-run'];
    this._setState('downloaded');
    this._emit({ type: 'downloaded', stage: 'downloaded', version: info.version });
    return { ok: true };
  }

  async installUpdate() {
    if (this._state !== 'downloaded') {
      return { ok: false, error: 'Update not yet downloaded.' };
    }

    try {
      const file = this._downloadedFilePath;
      if (file && fs.existsSync(file)) {
        // The installer is kept where only Administrators can write (or, in a non-elevated run, in the user's temp
        // folder). Hash it again right before running it anyway.
        let actual = null;
        try { actual = await sha256File(file); } catch { /* unreadable */ }
        if (!this._downloadedSha256 || actual !== this._downloadedSha256) {
          this._downloadedFilePath = null;
          this._setState('error');
          Logger.warn('UpdateService', 'Downloaded installer changed on disk since it was verified; refusing to run it.');
          return { ok: false, error: 'The downloaded installer no longer matches its SHA-256. Download it again.' };
        }
        Logger.info('UpdateService', `Launching downloaded installer: ${file}`);
        // quit only once the installer process really started: a failed spawn (AV block, missing file) keeps the app open
        await new Promise((resolve, reject) => {
          const child = spawn(file, this._installArgs || ['/S', '--updated', '--force-run'], { detached: true, stdio: 'ignore' });
          child.once('error', reject);
          child.once('spawn', () => { child.unref(); resolve(); });
        });

        setTimeout(() => {
          app.quit();
        }, 500);

        return { ok: true };
      }

      return { ok: false, error: 'Installer file not found on disk.' };
    } catch (err) {
      Logger.error('UpdateService', 'Error installing update:', err);
      return { ok: false, error: err?.message ?? String(err) };
    }
  }

  /** Where installers are kept until they run: protected when elevated; a dev (unpackaged) run never touches ProgramData. */
  _stagingOptions() {
    return { prefix: 'upd-', fallbackBase: path.join(app.getPath('temp'), 'DarkHubUpdates'), ...(app.isPackaged ? {} : { elevated: false }) };
  }

  /**
   * electron-updater checked the sha512 from latest.yml, but its file stays in the user's %LOCALAPPDATA%. Copy it into
   * the protected staging folder, checking that sha512 again on the bytes copied; only the copy is ever run.
   */
  async _stageElectronUpdaterDownload(info, stage = stageVerifiedInstaller) {
    const source = info?.downloadedFile;
    if (!source) throw new Error('electron-updater did not report the downloaded file');
    const sha512 = publishedSha512(info, source);
    if (!sha512) throw new Error('no published sha512 for the installer');
    const { fallbackBase, elevated } = this._stagingOptions();
    const staged = await stage({ source, sha512, fallbackBase, elevated });
    this._downloadedFilePath = staged.file;
    this._downloadedSha256 = staged.sha256;
    // what electron-updater's quitAndInstall(false, true) passes to the NSIS installer
    this._installArgs = ['--updated', '--force-run'];
    return staged;
  }

  /** The digest GitHub publishes for exactly this version and file. Anything else is null, and the download is refused. */
  async _publishedSha256(info) {
    try {
      const release = await this._fetchLatestGitHubRelease();
      if (release?.tag_name?.replace(/^v/, '') !== info.version) return null;
      const assets = Array.isArray(release?.assets) ? release.assets : [];
      const asset = assets.find((a) => a.name === info.assetName) || assets.find((a) => sameAssetName(a.name, info.assetName));
      if (!asset || /portable/i.test(asset.name)) return null;
      return assetSha256(asset);
    } catch (e) {
      Logger.warn('UpdateService', `Could not read the release digest: ${e?.message ?? e}`);
      return null;
    }
  }

  _fetchLatestGitHubRelease() {
    return new Promise((resolve, reject) => {
      const url = `https://api.github.com/repos/${this._repoOwner}/${this._repoName}/releases/latest`;
      const req = https.get(url, {
        headers: {
          'User-Agent': 'DarkHub-Suite-App/' + app.getVersion(),
          'Accept': 'application/vnd.github.v3+json'
        },
        timeout: 10000
      }, (res) => {
        if (res.statusCode === 404) { res.resume(); return resolve(null); }
        if (res.statusCode !== 200) { res.resume(); return reject(new Error(`GitHub API HTTP ${res.statusCode}`)); }

        let data = '';
        res.setEncoding('utf8');
        res.on('data', chunk => {
          data += chunk;
          if (data.length > 5 * 1024 * 1024) res.destroy(new Error('GitHub API response too large'));
        });
        res.on('error', reject);
        res.on('end', () => {
          try {
            resolve(JSON.parse(data));
          } catch (e) {
            reject(e);
          }
        });
      });

      req.on('error', reject);
      req.on('timeout', () => { req.destroy(); reject(new Error('GitHub API connection timeout')); });
    });
  }

  _isNewerVersion(latest, current) {
    const p1 = latest.split('.').map(n => parseInt(n, 10) || 0);
    const p2 = current.split('.').map(n => parseInt(n, 10) || 0);
    for (let i = 0; i < Math.max(p1.length, p2.length); i++) {
      const a = p1[i] || 0;
      const b = p2[i] || 0;
      if (a > b) return true;
      if (a < b) return false;
    }
    return false;
  }

  _registerIPC() {
    ipcMain.handle('updater:getStatus', () => ({
      currentVersion: app.getVersion(),
      state: this._state,
      updateInfo: this._updateInfo
    }));

    ipcMain.handle('updater:check', async () => this.checkForUpdates());
    ipcMain.handle('updater:download', async () => this.downloadUpdate());
    ipcMain.handle('updater:install', () => this.installUpdate());
  }

  _emit(payload) {
    if (this._mainWindow && !this._mainWindow.isDestroyed()) {
      this._mainWindow.webContents.send('updater:event', payload);
    }
  }

  destroy() {
    if (this._checkTimer) {
      clearTimeout(this._checkTimer);
      this._checkTimer = null;
    }
  }
}

export default new UpdateService();
