    return { ok: true, summary: { command: `powercfg /setactive ${POWER_GUIDS.high}` } };
  }

  async analyzeBalanced() {
    await this._fetchPowerPlans();
    return { ok: true, summary: { command: `powercfg /setactive ${POWER_GUIDS.balanced}` } };
  }

  async _getActiveSchemeGuid() {
    const r = await this._powercfg(['/getactivescheme']);
    const m = /([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})/i.exec(r.stdout);
    return m ? m[1].toLowerCase() : null;
  }

  /** Plans are matched by GUID (names are localized, and High Performance is hidden on many PCs). */
  async _ensurePlan(guid) {
    const plans = this.powerPlans || await this._fetchPowerPlans();
    if (plans.some((p) => p.guid === guid)) return { ok: true, created: false };
    // The built-in scheme exists in the system even when not listed: duplicate it under the same GUID.
    const dup = await this._powercfg(['/duplicatescheme', guid, guid]);
    if (dup.code !== 0) return { ok: false, error: dup.stderr || dup.stdout || 'Plano de energia indisponível neste PC' };
    await this._fetchPowerPlans();
    return { ok: true, created: true };
  }

  _rememberPrevious(guid) {
    try {
      fs.writeFileSync(this._statePath(), JSON.stringify({ guid, savedAt: Date.now() }), 'utf8');
    } catch { /* best effort */ }
  }

  _readPrevious() {
    try {
      return JSON.parse(fs.readFileSync(this._statePath(), 'utf8'))?.guid || null;
    } catch {
      return null;
    }
  }

  _result(status, message, extra = {}) {