/**
 * electron/configManager.js
 * 
 * Sistema simples e centralizado de configuração persistente.
 * 
 * Vantagens:
 * - Tudo em um só lugar (userData/config.json)
 * - Fácil de extender
 * - Seguro (não expõe secrets sensíveis)
 */

import fs from 'node:fs/promises'
import path from 'node:path'
import { app } from 'electron'

const CONFIG_PATH = path.join(app.getPath('userData'), 'config.json')
const DEFAULT_LICENSE_VERIFY_URL = 'https://dji9421ikasfasf.darkhub.ink/api/verify-license'

let _configCache = null

function mergeDefaultConfig(config = {}) {
  const defaults = getDefaultConfig()
  return {
    ...defaults,
    ...config,
    license: {
      ...defaults.license,
      ...(config.license || {})
    },
    app: {
      ...defaults.app,
      ...(config.app || {})
    },
    telemetry: {
      ...defaults.telemetry,
      ...(config.telemetry || {})
    },
    features: {
      ...defaults.features,
      ...(config.features || {})
    }
  }
}

function shouldMigrateVerifyUrl(value) {
  if (!value) return true
  const normalized = String(value).trim()
  return (
    /^(http:\/\/)?(127\.0\.0\.1|localhost)(:\d+)?\//i.test(normalized)
    || /your-domain\.com/i.test(normalized)
    || /example\.(com|org|net)/i.test(normalized)
    || /luluhub\.shop/i.test(normalized)
    || /darkhub\.space/i.test(normalized)
  )
}

export async function loadConfig() {
  if (_configCache) return _configCache

  try {
    const data = await fs.readFile(CONFIG_PATH, 'utf8')
    _configCache = mergeDefaultConfig(JSON.parse(data))
    if (shouldMigrateVerifyUrl(_configCache.license?.verifyUrl)) {
      _configCache.license.verifyUrl = DEFAULT_LICENSE_VERIFY_URL
      await saveConfig(_configCache)