# --- lines from 246 ---
    const after = parseDhSnapLines(out, 'DHAFT');
    const bad = [];
    if (timer) {
      const want = snapBcd ? bcdValueToArg(snapBcd.disabledynamictick) : null;
      const got = bcdValueToArg(after.disabledynamictick);
      if (want !== got) bad.push('disabledynamictick');
    }
    if (lastAccess) {
      const want = Number.isInteger(snapLa?.value) && snapLa.value >= 0 && snapLa.value <= 3 ? snapLa.value : 2;
      if (after.lastaccess !== undefined && after.lastaccess !== '-' && Number.parseInt(after.lastaccess, 10) !== want) bad.push('disablelastaccess');
    }
    if (bad.length) return { ok: false, error: `Não foi possível restaurar: ${bad.join(', ')}` };
    if (timer) DeepTweaksEngine.clearExtra(BCD_EXTRA);
    if (lastAccess) DeepTweaksEngine.clearExtra(LASTACCESS_EXTRA);
    return { ok: true };
  }

  _pieces({ tweaks = [], timer = false, lastAccess = false }) {
    return [...tweaks, ...(timer ? [BCD_EXTRA] : []), ...(lastAccess ? [LASTACCESS_EXTRA] : [])];
  }

  /** After a VERIFIED apply: claim the shared pieces and record the ":applied" marker the status reads. */
  _markComposite(opId, spec) {
    claimShared(DeepTweaksEngine, opId, this._pieces(spec));
    markApplied(DeepTweaksEngine, opId);
  }

  /**
   * Reverts only the pieces no other still-applied operation claims (Hardcore and Kernel share the NTFS last-access
   * value; Kernel and Timer share the BCD dynamic tick; Kernel and the MMCSS operation share tweak:mmcssGames...).
   * On success releases this operation's claims and clears its ":applied" marker.
   */
  async _revertComposite(opId, { tweaks = [], timer = false, lastAccess = false }) {
    const pieces = this._pieces({ tweaks, timer, lastAccess });
    const { free, kept } = partitionShared(DeepTweaksEngine, opId, pieces);
    const problems = [];
    const freeTweaks = tweaks.filter((t) => free.includes(t));
    if (freeTweaks.length) {
      const reg = await DeepTweaksEngine.revertTweaks(freeTweaks);
      if (!reg.ok) problems.push(reg.error);
    }
    const t = timer && free.includes(BCD_EXTRA);
    const la = lastAccess && free.includes(LASTACCESS_EXTRA);
    if (t || la) {
      const low = await this._revertLowLevel({ timer: t, lastAccess: la });
      if (!low.ok) problems.push(low.error);
    }
    if (problems.length) return { ok: false, error: problems.join(' | ') };
    releaseShared(DeepTweaksEngine, opId, pieces);
    clearApplied(DeepTweaksEngine, opId);
    const keptNote = kept.length ? ` Mantido(s) porque outra otimização aplicada ainda usa: ${kept.map((p) => PIECE_LABEL[p] || p).join(', ')}.` : '';
    return { ok: true, keptNote, kept };
  }

  /**
# --- lines from 416 ---
    const lines = [];
    for (const a of ['CPMINCORES', 'CPMAXCORES']) {
      const val = Number.parseInt(snap[a], 10);
      if (Number.isInteger(val) && val >= 0 && val <= 100) lines.push(`& powercfg.exe /setacvalueindex ${snap.scheme} SUB_PROCESSOR ${a} ${val} | Out-Null\r\nDhCheck 'powercfg ${a}'`);
    }
    if (!lines.length) return { ok: false, error: 'Snapshot sem valores utilizáveis.' };
    lines.push(`& powercfg.exe /setactive ${snap.scheme} | Out-Null\r\nDhCheck 'powercfg /setactive'`);
    const r = await this._runMarked(lines.join('\r\n'), 60000);