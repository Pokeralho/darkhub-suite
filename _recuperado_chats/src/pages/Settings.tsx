import React, { useEffect, useState } from 'react'
import { Bug, Loader2, ShieldCheck, Activity, Save, AppWindow } from 'lucide-react'
import { useI18n } from '../i18n/I18nProvider'
import type { SupportedLang } from '../i18n/messages'
import { HelpTip } from '../components/HelpTip'

export default function SettingsPage() {
  const { lang, setLang, t } = useI18n()
  const [vaultAutoLockMinutes, setVaultAutoLockMinutes] = useState<number>(() => {
    const raw = localStorage.getItem('darkhub.vault.autoLockMin')
    const n = raw ? Number(raw) : 10
    if (!Number.isFinite(n) || n < 0) return 10
    return Math.trunc(n)
  })
  const [telemetry, setTelemetry] = useState({
    bugReportsEnabled: true
  })
  const [telemetryBusy, setTelemetryBusy] = useState(false)
  const [telemetryStatus, setTelemetryStatus] = useState<{ ok: boolean; msg: string } | null>(null)
  
  const [liveServices, setLiveServices] = useState({
    latencyGuardian: true,
    overlay: true,
    autoClicker: true
  })
  const [liveServicesBusy, setLiveServicesBusy] = useState(false)
  const [liveServicesStatus, setLiveServicesStatus] = useState<{ ok: boolean; msg: string } | null>(null)

  const [closeToTray, setCloseToTray] = useState(true)
  const [windowBehaviorBusy, setWindowBehaviorBusy] = useState(false)
  const [windowBehaviorStatus, setWindowBehaviorStatus] = useState<{ ok: boolean; msg: string } | null>(null)

  useEffect(() => {
    let alive = true
    window.darkhub?.settings?.getConfig?.().then((res) => {
      if (!alive || !res?.ok) return
      const next = res.config?.telemetry ?? {}
      const ls = res.config?.liveServices ?? {}
      const appCfg = res.config?.app ?? {}
      setTelemetry({
        bugReportsEnabled: next.bugReportsEnabled !== false
      })
      setLiveServices({
        latencyGuardian: ls.latencyGuardian !== false,
        overlay: ls.overlay !== false,
        autoClicker: ls.autoClicker !== false
      })
      setCloseToTray(appCfg.closeToTray !== false)
    }).catch(() => {})
    return () => {
      alive = false
    }
  }, [])

  useEffect(() => {
    localStorage.setItem('darkhub.vault.autoLockMin', String(vaultAutoLockMinutes))
    if (window.darkhub?.vault?.setAutoLockMinutes) {
      window.darkhub.vault.setAutoLockMinutes(vaultAutoLockMinutes)
    }
  }, [vaultAutoLockMinutes])

  const saveTelemetry = async () => {
    setTelemetryBusy(true)
    setTelemetryStatus(null)
    try {
      const res = await window.darkhub?.settings?.updateTelemetry?.(telemetry)
      if (res?.ok) {
        setTelemetry(res.telemetry)
        setTelemetryStatus({ ok: true, msg: 'Telemetria de bugs salva.' })
      } else {
        setTelemetryStatus({ ok: false, msg: res?.error ?? 'Falha ao salvar telemetria.' })
      }
    } catch (err: any) {
      setTelemetryStatus({ ok: false, msg: err?.message ?? String(err) })
    } finally {
      setTelemetryBusy(false)
    }
  }

  const saveLiveServices = async () => {
    setLiveServicesBusy(true)
    setLiveServicesStatus(null)
    try {
      // @ts-ignore - added live services to our custom ipc types
      const res = await window.darkhub?.settings?.updateLiveServices?.(liveServices)
      if (res?.ok) {
        setLiveServices(res.liveServices)
        setLiveServicesStatus({ ok: true, msg: 'Servicos atualizados. Requer reinicio para aplicar todas as mudancas.' })
      } else {
        setLiveServicesStatus({ ok: false, msg: res?.error ?? 'Falha ao salvar servicos.' })
      }
    } catch (err: any) {
      setLiveServicesStatus({ ok: false, msg: err?.message ?? String(err) })
    } finally {
      setLiveServicesBusy(false)
    }
  }

  const saveWindowBehavior = async (nextValue: boolean) => {
    setCloseToTray(nextValue)
    setWindowBehaviorBusy(true)
    setWindowBehaviorStatus(null)
    try {
      const res = await window.darkhub?.settings?.updateWindowBehavior?.({ closeToTray: nextValue })
      if (res?.ok) {
        setCloseToTray(res.app?.closeToTray !== false)
        setWindowBehaviorStatus({ ok: true, msg: 'Preferencia salva.' })
      } else {
        setCloseToTray(!nextValue)
        setWindowBehaviorStatus({ ok: false, msg: res?.error ?? 'Falha ao salvar preferencia.' })
      }
    } catch (err: any) {
      setCloseToTray(!nextValue)
      setWindowBehaviorStatus({ ok: false, msg: err?.message ?? String(err) })
    } finally {
      setWindowBehaviorBusy(false)
    }
  }

  return (

# --- chunk ---

              checked={liveServices.autoClicker}
              onChange={(e) => setLiveServices((prev) => ({ ...prev, autoClicker: e.target.checked }))}
              className="h-4 w-4 rounded border-slate-700 bg-slate-900 text-indigo-600 focus:ring-indigo-500"
            />
            <span className="text-sm text-slate-300">Auto Clicker</span>
          </label>
          <label className="flex items-center gap-3 p-3 rounded-lg border border-slate-800 bg-slate-950 hover:border-indigo-500/30 transition-colors cursor-pointer">
            <input
              type="checkbox"
              checked={liveServices.overlay}
              onChange={(e) => setLiveServices((prev) => ({ ...prev, overlay: e.target.checked }))}
              className="h-4 w-4 rounded border-slate-700 bg-slate-900 text-indigo-600 focus:ring-indigo-500"
            />
            <span className="text-sm text-slate-300">Gaming Overlay</span>
          </label>
        </div>

        <div className="flex flex-wrap gap-2">
          <button
            onClick={saveLiveServices}
            disabled={liveServicesBusy}
            className="px-4 py-2 bg-indigo-600 hover:bg-indigo-500 text-white rounded-lg transition-colors disabled:opacity-50 flex items-center gap-2"
          >
            {liveServicesBusy ? <Loader2 size={16} className="animate-spin" /> : <Save size={16} />}
            <span>Salvar Serviços</span>
          </button>
        </div>

        {liveServicesStatus ? (
          <div className={`text-sm rounded-lg border p-3 ${
            liveServicesStatus.ok
              ? 'border-indigo-500/20 bg-indigo-500/10 text-indigo-300'
              : 'border-red-500/20 bg-red-500/10 text-red-300'
          }`}>
            {liveServicesStatus.msg}
          </div>
        ) : null}
      </div>

      <div className="p-6 rounded-xl border border-slate-800 bg-slate-900 space-y-4">
        <div className="flex items-center justify-between">
          <div className="flex items-start gap-3">
            <div className="p-2 bg-slate-800 rounded-lg text-sky-400">
              <AppWindow size={18} />
            </div>
            <div>
              <h2 className="text-sm font-semibold text-slate-200">Comportamento da Janela</h2>
              <p className="text-xs text-slate-500">Escolha o que acontece ao clicar no X para fechar o DarkHub.</p>
            </div>
          </div>

          <label className="flex items-center gap-2 text-sm text-slate-300">
            {windowBehaviorBusy ? <Loader2 size={16} className="animate-spin text-slate-400" /> : null}
            <input
              type="checkbox"
              checked={closeToTray}
              disabled={windowBehaviorBusy}
              onChange={(e) => saveWindowBehavior(e.target.checked)}
              className="h-4 w-4 rounded border-slate-700 bg-slate-950 text-sky-600 focus:ring-sky-500"
            />
            Minimizar para a bandeja ao fechar
          </label>
        </div>

        <p className="text-xs text-slate-500">
          {closeToTray
            ? 'Ao clicar em fechar, o DarkHub continua rodando na bandeja do sistema.'
            : 'Ao clicar em fechar, o DarkHub sera encerrado completamente.'}
        </p>

        {windowBehaviorStatus ? (
          <div className={`text-sm rounded-lg border p-3 ${
            windowBehaviorStatus.ok
              ? 'border-sky-500/20 bg-sky-500/10 text-sky-300'
              : 'border-red-500/20 bg-red-500/10 text-red-300'
          }`}>
            {windowBehaviorStatus.msg}
          </div>
        ) : null}
      </div>

      <div className="p-6 rounded-xl border border-slate-800 bg-slate-900 space-y-4">
        <div className="flex items-center justify-between">
          <div className="flex items-start gap-3">
            <div className="p-2 bg-slate-800 rounded-lg text-emerald-400">
              <ShieldCheck size={18} />
            </div>
            <div>
              <h2 className="text-sm font-semibold text-slate-200">{t('settings.security')}</h2>
              <p className="text-xs text-slate-500">{t('settings.securityHint')}</p>
            </div>
          </div>
        </div>

        <div className="flex items-center justify-between gap-4">
          <div className="flex items-center gap-2 text-sm text-slate-300">
            <span>{t('settings.vaultAutoLock')}</span>
            <HelpTip
              title={t('help.settings.vaultAutoLock.title')}
              description={t('help.settings.vaultAutoLock.desc')}
              sections={[
                { title: t('help.settings.vaultAutoLock.sections.input.title'), content: t('help.settings.vaultAutoLock.sections.input.desc') },
                { title: t('help.settings.vaultAutoLock.sections.behavior.title'), content: t('help.settings.vaultAutoLock.sections.behavior.desc') }
              ]}
              example={t('help.settings.vaultAutoLock.example')}
              buttonLabel={t('help.button')}
            />
          </div>
          <input
            type="number"
            min={0}
            max={240}
            value={vaultAutoLockMinutes}
            onChange={(e) => setVaultAutoLockMinutes(Math.max(0, Math.min(240, Math.trunc(Number(e.target.value) || 0))))}
            className="w-28 bg-slate-950 border border-slate-800 text-slate-200 rounded-lg px-3 py-2 focus:outline-none focus:border-blue-500"
          />
        </div>
      </div>
    </div>
  )
}


# --- chunk ---


      <div className="p-6 rounded-xl border border-slate-800 bg-slate-900 space-y-4">
        <div className="flex items-center justify-between">
          <div className="flex items-start gap-3">
            <div className="p-2 bg-slate-800 rounded-lg text-emerald-400">
              <ShieldCheck size={18} />
            </div>
            <div>
              <h2 className="text-sm font-semibold text-slate-200">{t('settings.security')}</h2>
              <p className="text-xs text-slate-500">{t('settings.securityHint')}</p>
            </div>
          </div>
        </div>

        <div className="flex items-center justify-between gap-4">
          <div className="flex items-center gap-2 text-sm text-slate-300">
            <span>{t('settings.vaultAutoLock')}</span>
            <HelpTip
              title={t('help.settings.vaultAutoLock.title')}
              description={t('help.settings.vaultAutoLock.desc')}
              sections={[
                { title: t('help.settings.vaultAutoLock.sections.input.title'), content: t('help.settings.vaultAutoLock.sections.input.desc') },
                { title: t('help.settings.vaultAutoLock.sections.behavior.title'), content: t('help.settings.vaultAutoLock.sections.behavior.desc') }
              ]}
              example={t('help.settings.vaultAutoLock.example')}
              buttonLabel={t('help.button')}
            />
          </div>
          <input
            type="number"
            min={0}
            max={240}
            value={vaultAutoLockMinutes}
            onChange={(e) => setVaultAutoLockMinutes(Math.max(0, Math.min(240, Math.trunc(Number(e.target.value) || 0))))}
            className="w-28 bg-slate-950 border border-slate-800 text-slate-200 rounded-lg px-3 py-2 focus:outline-none focus:border-blue-500"
          />
        </div>
      </div>
    </div>
  )
}


# --- chunk ---

import React, { useEffect, useState } from 'react'
import { Bug, Loader2, ShieldCheck, Activity, Save, AppWindow } from 'lucide-react'
import { useI18n } from '../i18n/I18nProvider'
import type { SupportedLang } from '../i18n/messages'
import { HelpTip } from '../components/HelpTip'

export default function SettingsPage() {
  const { lang, setLang, t } = useI18n()
  const [vaultAutoLockMinutes, setVaultAutoLockMinutes] = useState<number>(() => {
    const raw = localStorage.getItem('darkhub.vault.autoLockMin')
    const n = raw ? Number(raw) : 10
    if (!Number.isFinite(n) || n < 0) return 10
    return Math.trunc(n)
  })
  const [telemetry, setTelemetry] = useState({
    bugReportsEnabled: true
  })
  const [telemetryBusy, setTelemetryBusy] = useState(false)
  const [telemetryStatus, setTelemetryStatus] = useState<{ ok: boolean; msg: string } | null>(null)
  
  const [liveServices, setLiveServices] = useState({
    latencyGuardian: true,
    overlay: true,
    autoClicker: true
  })

# --- chunk ---

import React, { useEffect, useState } from 'react'
import { Bug, Loader2, ShieldCheck, Activity, Save, AppWindow } from 'lucide-react'
import { useI18n } from '../i18n/I18nProvider'
import type { SupportedLang } from '../i18n/messages'
import { HelpTip } from '../components/HelpTip'

export default function SettingsPage() {
  const { lang, setLang, t } = useI18n()
  const [vaultAutoLockMinutes, setVaultAutoLockMinutes] = useState<number>(() => {
    const raw = localStorage.getItem('darkhub.vault.autoLockMin')
    const n = raw ? Number(raw) : 10
    if (!Number.isFinite(n) || n < 0) return 10
    return Math.trunc(n)
  })
  const [telemetry, setTelemetry] = useState({
    bugReportsEnabled: true
  })
  const [telemetryBusy, setTelemetryBusy] = useState(false)
  const [telemetryStatus, setTelemetryStatus] = useState<{ ok: boolean; msg: string } | null>(null)
  
  const [liveServices, setLiveServices] = useState({
    latencyGuardian: true,
    overlay: true,
    autoClicker: true
  })
  const [liveServicesBusy, setLiveServicesBusy] = useState(false)
  const [liveServicesStatus, setLiveServicesStatus] = useState<{ ok: boolean; msg: string } | null>(null)

  const [closeToTray, setCloseToTray] = useState(true)
  const [windowBehaviorBusy, setWindowBehaviorBusy] = useState(false)

# --- chunk ---

import React, { useEffect, useState } from 'react'
import { Bug, Loader2, ShieldCheck, Activity, Save, AppWindow } from 'lucide-react'
import { useI18n } from '../i18n/I18nProvider'
import type { SupportedLang } from '../i18n/messages'
import { HelpTip } from '../components/HelpTip'

export default function SettingsPage() {
  const { lang, setLang, t } = useI18n()
  const [vaultAutoLockMinutes, setVaultAutoLockMinutes] = useState<number>(() => {
    const raw = localStorage.getItem('darkhub.vault.autoLockMin')