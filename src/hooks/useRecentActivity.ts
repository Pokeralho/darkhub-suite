import { useSyncExternalStore } from 'react'

export type ActivityType =
  | 'gameStarted'
  | 'gameStopped'
  | 'gameUpdated'
  | 'bulkGamesImported'
  | 'optimization'
  | 'security'
  | 'junkClean'
  | 'benchmark'
  | 'system'

export interface ActivityEntry {
  id: string
  type: ActivityType
  label: string
  sublabel?: string
  /** gameStopped: length of the session */
  durationSeconds?: number
  /** bulkGamesImported: how many games */
  count?: number
  timestamp: number
}

type Translate = (key: string, pt: string) => string

const STORAGE_KEY = 'darkhub.dashboard.recentActivity'
const MAX_ENTRIES = 20

function loadPersisted(): ActivityEntry[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY)
    if (!raw) return []
    const parsed = JSON.parse(raw)
    if (!Array.isArray(parsed)) return []
    return parsed.slice(0, MAX_ENTRIES)
  } catch {
    return []
  }
}

function persist(entries: ActivityEntry[]) {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(entries.slice(0, MAX_ENTRIES)))
  } catch {}
}

function formatDuration(seconds: number): string {
  if (seconds < 60) return `${seconds}s`
  if (seconds < 3600) return `${Math.round(seconds / 60)}min`
  return `${(seconds / 3600).toFixed(1)}h`
}

let idCounter = 0
function makeId() {
  return `act_${Date.now()}_${++idCounter}`
}

// The list lives outside React: a game that starts or closes while another screen is open must be recorded too.
let entries: ActivityEntry[] | null = null
const listeners = new Set<() => void>()
const current = () => (entries ??= loadPersisted())
function commit(next: ActivityEntry[]) {
  entries = next
  persist(next)
  listeners.forEach((l) => l())
}

// the dashboard's quick actions push without a timestamp: stamp it here (they showed "há NaN d")
export function pushActivity(entry: Omit<ActivityEntry, 'id' | 'timestamp'> & { timestamp?: number }) {
  const timestamp = Number.isFinite(entry.timestamp) ? Number(entry.timestamp) : Date.now()
  commit([{ ...entry, timestamp, id: makeId() }, ...current()].slice(0, MAX_ENTRIES))
}

/** Records library events for as long as the app is open. Called once by App; returns the unsubscribe. */
export function startActivityLog(): () => void {
  const library = window.darkhub?.library
  if (!library) return () => {}
  const offs = [
    library.onGameStarted?.((data: any) => {
      pushActivity({ type: 'gameStarted', label: data?.gameName ?? '', timestamp: data?.timestamp })
    }),
    library.onGameStopped?.((data: any) => {
      pushActivity({
        type: 'gameStopped',
        label: data?.gameName ?? '',
        durationSeconds: typeof data?.durationSeconds === 'number' ? data.durationSeconds : undefined,
        timestamp: data?.timestamp
      })
    }),
    library.onActivityLogged?.((data: any) => {
      if (data?.type === 'gameStarted' || data?.type === 'gameStopped') return
      pushActivity({
        type: (data?.type as ActivityType) ?? 'system',
        label: data?.label ?? data?.gameName ?? '',
        sublabel: data?.sublabel,
        count: typeof data?.count === 'number' ? data.count : undefined,
        timestamp: data?.timestamp
      })
    })
  ]
  return () => offs.forEach((off) => { if (typeof off === 'function') off() })
}

/** Texts of an entry in the current language (entries keep facts, not sentences, so switching language works). */
export function activityText(a: ActivityEntry, t: Translate): { label: string; sublabel?: string } {
  if (a.type === 'bulkGamesImported' && typeof a.count === 'number') {
    return { label: t('dashboard.act.imported', '{n} jogo(s) importado(s)').replace('{n}', String(a.count)) }
  }
  const isGame = a.type === 'gameStarted' || a.type === 'gameStopped' || a.type === 'gameUpdated'
  const label = a.label || (isGame ? t('dashboard.act.game', 'Jogo') : t('dashboard.act.generic', 'Atividade'))
  if (a.type === 'gameStarted') return { label, sublabel: t('dashboard.act.started', 'Iniciado') }
  if (a.type === 'gameStopped') {
    if (typeof a.durationSeconds === 'number') return { label, sublabel: t('dashboard.act.session', 'Sessão de {d}').replace('{d}', formatDuration(a.durationSeconds)) }
    // entries saved by older versions already carry their sentence
    return { label, sublabel: a.sublabel ?? t('dashboard.act.ended', 'Encerrado') }
  }
  return { label, sublabel: a.sublabel }
}

export function timeAgo(ts: number, t: Translate, now = Date.now()): string {
  if (!Number.isFinite(ts)) return ''
  const diff = Math.floor((now - ts) / 1000)
  if (diff < 60) return t('dashboard.ago.now', 'agora mesmo')
  if (diff < 3600) return t('dashboard.ago.min', 'há {n} min').replace('{n}', String(Math.floor(diff / 60)))
  if (diff < 86400) return t('dashboard.ago.h', 'há {n} h').replace('{n}', String(Math.floor(diff / 3600)))
  return t('dashboard.ago.d', 'há {n} d').replace('{n}', String(Math.floor(diff / 86400)))
}

const subscribe = (l: () => void) => { listeners.add(l); return () => { listeners.delete(l) } }

export function useRecentActivity() {
  const activities = useSyncExternalStore(subscribe, current, current)
  return { activities, push: pushActivity }
}
