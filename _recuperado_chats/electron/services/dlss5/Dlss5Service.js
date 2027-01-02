    const queries = [
      'reg query "HKCU\\Software\\Valve\\Steam" /v SteamPath',
      'reg query "HKLM\\SOFTWARE\\WOW6432Node\\Valve\\Steam" /v InstallPath',
      'reg query "HKLM\\SOFTWARE\\Valve\\Steam" /v InstallPath'
    ];

    for (const q of queries) {
      try {
        // execSync returns the stdout string itself (destructuring it yielded
        // undefined, so the registry lookup never worked).
        const stdout = execSync(q, { windowsHide: true, encoding: 'utf8', timeout: 5000, stdio: ['ignore', 'pipe', 'ignore'] });
        for (const line of String(stdout || '').split(/\r?\n/)) {
          const match = line.match(/(?:SteamPath|InstallPath)\s+REG_SZ\s+(.+)$/i);
          if (match && match[1]) {
            const p = match[1].trim().replace(/\//g, '\\');
            if (fsRaw.existsSync(path.join(p, 'steam.exe'))) {
              return p;
            }
          }
        }
      } catch {}
    }

    const defaults = [
      'C:\\Program Files (x86)\\Steam',
      'C:\\Program Files\\Steam',
      'D:\\Steam',
      'E:\\Steam'
    ];
    for (const dp of defaults) {
      if (fsRaw.existsSync(path.join(dp, 'steam.exe'))) return dp;
    }
    return null;
  }

  getLibraryPaths(steamPath) {
    const paths = [steamPath];
    const vdfPath = path.join(steamPath, 'steamapps', 'libraryfolders.vdf');
    if (!fsRaw.existsSync(vdfPath)) return paths;
    try {
      const vdf = fsRaw.readFileSync(vdfPath, 'utf8');
      const matches = [...vdf.matchAll(/"path"\s+"([^"]+)"/g)];
      for (const m of matches) {
        const libPath = path.normalize(m[1].replace(/\\\\/g, '\\'));
        if (!paths.includes(libPath) && fsRaw.existsSync(libPath)) {
          paths.push(libPath);
        }
      }
    } catch {}
    return paths;
  }

  async getInstalledSteamGames() {
    const steamPath = this.getSteamPath();
    if (!steamPath) return [];
    const libPaths = this.getLibraryPaths(steamPath);
    const games = [];
    const ignoredApps = new Set([
      '228980', '431960', '966610', '1391110', '1070560', '1628350', '1493710', '250820'
    ]);

    for (const lib of libPaths) {
      const appsDir = path.join(lib, 'steamapps');
      if (!fsRaw.existsSync(appsDir)) continue;
      try {
        const files = await fs.readdir(appsDir);
        for (const f of files) {
          if (f.startsWith('appmanifest_') && f.endsWith('.acf')) {
            try {
              const acf = await fs.readFile(path.join(appsDir, f), 'utf8');
              const idMatch = acf.match(/"appid"\s+"([^"]+)"/);
              const nameMatch = acf.match(/"name"\s+"([^"]+)"/);
              const dirMatch = acf.match(/"installdir"\s+"([^"]+)"/);
              if (idMatch && nameMatch && dirMatch) {
                const appId = idMatch[1];
                if (ignoredApps.has(appId)) continue;
                const gameDir = path.join(appsDir, 'common', dirMatch[1]);
                if (fsRaw.existsSync(gameDir)) {
                  const manifestPath = path.join(gameDir, MANIFEST_NAME);
                  let isApplied = fsRaw.existsSync(manifestPath);
                  if (!isApplied) {
                    isApplied = fsRaw.existsSync(path.join(gameDir, 'nvngx_dlssnr.dll'));
                  }

                  games.push({
                    appId,
                    name: nameMatch[1],
                    installDir: gameDir,
                    headerUrl: `https://cdn.cloudflare.steamstatic.com/steam/apps/${appId}/header.jpg`,
                    isApplied
                  });
                }
              }
            } catch {}
          }
        }
      } catch {}
    }

    return games.sort((a, b) => a.name.localeCompare(b.name));
  }

  async detectGpu() {
    if (process.platform !== 'win32') {
      return { vendor: 'other', model: 'Desconhecido', isRtx: false, isAmd: false, defaultProfile: 'nvidia' };
    }

    try {
      const script = `
        Get-CimInstance Win32_VideoController | Select-Object -Property Name, DriverVersion, AdapterRAM | ConvertTo-Json -Compress