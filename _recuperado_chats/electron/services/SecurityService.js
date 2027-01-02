        // process: re-validate so a tampered file cannot inject arbitrary hosts entries.
        if (Array.isArray(parsed.phishingDomains)) {
          this.customPhishingDomains = parsed.phishingDomains.map(d => String(d).trim().toLowerCase()).filter((d) => HOSTNAME_RE.test(d));
        }
        if (Array.isArray(parsed.keywords)) this.customKeywords = parsed.keywords.map(k => String(k).trim().toLowerCase()).filter(Boolean);
        if (Array.isArray(parsed.brands)) this.customBrands = parsed.brands;
        this.customFileHashes = normalizeFileHashes(parsed.fileHashes);
        Logger.info('SecurityService', `Loaded ${this.customPhishingDomains.length} community phishing rules.`);
      }
      const fp = this._getFeedHashesPath();
      if (fs.existsSync(fp)) {
        this.feedFileHashes = normalizeFileHashes(JSON.parse(fs.readFileSync(fp, 'utf8'))?.fileHashes);
        this._mergedHashes = null;
      }
      const fp = this._getFeedHashesPath();
      if (fs.existsSync(fp)) {
        this.feedFileHashes = normalizeFileHashes(JSON.parse(fs.readFileSync(fp, 'utf8'))?.fileHashes);
        this._mergedHashes = null;
      }
    } catch (e) {
      Logger.warn('SecurityService', `Failed to load community rules: ${e?.message ?? e}`);
    }
  }

  getCommunityRules() {
    return {
      ok: true,
      defaultsCount: this.phishingDomains.length,
      customPhishingDomains: this.customPhishingDomains,
      customKeywords: this.customKeywords,