
  isDarkOS() {
    try {
      return this.fs.existsSync(this.manifestPath)
    } catch {
      return false
    }
  }

  /** Installed module wins; the bundled copy is only a fallback. Both files must exist. */
  resolveCli() {
    const candidates = [
      { dir: path.win32.join(this.root, 'bin'), source: 'installed' },
      ...(this.bundledDir ? [{ dir: this.bundledDir, source: 'bundled' }] : [])
    ]
    for (const c of candidates) {
      const cli = path.join(c.dir, CLI_FILE)
      const mod = path.join(c.dir, MODULE_FILE)
      try {
        if (this.fs.existsSync(cli) && this.fs.existsSync(mod)) return { cliPath: cli, modulePath: mod, source: c.source }
      } catch { /* ignore */ }
    }
    return null
  }
