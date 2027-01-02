import React, { useEffect, useRef, useState } from 'react'
import { useI18n } from '../i18n/I18nProvider'
import { Zap, Loader2 } from 'lucide-react'
import { HelpTip } from '../components/HelpTip'
 
type LatencyPayload = {
  ok: boolean
  config?: any
  status?: any
  metrics?: any
}
 
export default function UltraLowLatency() {
  const { t } = useI18n()
  const [data, setData] = useState<LatencyPayload | null>(null)
  const [loading, setLoading] = useState(false)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [dirty, setDirty] = useState(false)
  const dirtyRef = useRef(false)
  const hotkeyEditingRef = useRef(false)
  const [uiMode, setUiMode] = useState<'simple' | 'advanced'>(() => {
    try {
      const v = localStorage.getItem('darkhub.ullm.mode')
      return v === 'advanced' ? 'advanced' : 'simple'
    } catch {
      return 'simple'
    }
  })
  const [lastApplied, setLastApplied] = useState<any>(null)
 
  const [gameExePath, setGameExePath] = useState('')
  const [auto, setAuto] = useState(false)
  const [hotkey, setHotkey] = useState('Ctrl+F1')
  const [pingHost, setPingHost] = useState('1.1.1.1')
  const [hotkeyEditing, setHotkeyEditing] = useState(false)
  const [overlayEnabled, setOverlayEnabled] = useState(false)
  const [shieldEnabled, setShieldEnabled] = useState(false)
  const [shieldDeltaMs, setShieldDeltaMs] = useState(30)
  const [shieldMinMs, setShieldMinMs] = useState(80)
  const [shieldBeep, setShieldBeep] = useState(false)
  const [smartCleanMinutes, setSmartCleanMinutes] = useState(0)
  const [smartCleanDuringGaming, setSmartCleanDuringGaming] = useState(false)
  const [gpuPollingEnabled, setGpuPollingEnabled] = useState(false)
  const [tweaks, setTweaks] = useState<any>({
    powerPlanHigh: true,
    timerResolution05: false,
    processPriorityHigh: true,
    disableFullscreenOptimizations: false,
    disableMouseAcceleration: true,
    gpuHighPerformance: false,
    qosForExe: false,
    disableNagle: false,
    killBackground: false,
    dnsCloudflare: false
  })
 
  useEffect(() => {
    dirtyRef.current = dirty
  }, [dirty])

  useEffect(() => {
    hotkeyEditingRef.current = hotkeyEditing
  }, [hotkeyEditing])

  const markDirty = () => {
    dirtyRef.current = true
    setDirty(true)
  }

  const enableStable = async () => {
    setError(null)
    if (!window.darkhub?.latency) return
    setLoading(true)
    try {
      const res = await window.darkhub.latency.enableUltraStable({
        gameExePath,
        auto,
        hotkey,
        pingHost,
        overlayEnabled,
        shieldEnabled,
        shieldDeltaMs,
        shieldMinMs,
        shieldBeep
      })
      if (!res?.ok) setError(res?.error ?? 'Falha ao ativar.')
      if (res?.applied) setLastApplied(res.applied)
      await refresh()
    } catch (e: any) {
      setError(e?.message ?? String(e))
    } finally {
      setLoading(false)
    }
  }

  const toggleStable = async () => {
    if (data?.status?.ultraEnabled) return disable()
    return enableStable()
  }