/// <reference types="vite/client" />

/** code: see classifyError in electron/services/youtube/ytdlpCommand.js; text in the locale key youtube.err.<code>. */
export type YoutubeFailure = { ok: false; code: string; detail?: string };
export type YoutubeInfo =
  | { isPlaylist: true; title: string; author: string; thumbnail: string; itemCount: number; entries: { id: string; title: string; duration: number; uploader: string }[] }
  | {
      isPlaylist: false; title: string; author: string; thumbnail: string; duration: number; viewCount: number; maxHeight: number;
      formats: { id: string; ext?: string; vcodec?: string; acodec?: string; resolution: string | null; fps: number | null; filesize: number | null; formatNote: string | null }[];
    };
export type YoutubeProgress = {
  stage: 'item' | 'video' | 'audio' | 'file' | 'processing'; percent: number; currentItem: number; totalItems: number;
  totalBytes?: number | null; speedBps?: number | null; etaSec?: number | null;
};

export interface UsbPort {
  instanceId: string; name: string; kind: 'input' | 'keyboard' | 'mouse' | 'gamepad' | 'storage' | 'camera' | 'audio' | 'serial' | 'hid' | 'other';
  port: number; hub: number; status: string; enabled: boolean; problemCode: number; children: { instanceId: string; name: string; class: string }[];
}
export interface HubError { path: string; message: string }
export interface HubHardware { osBuild: number | null; cpuVendor: string | null; gpuVendors: string[]; gpuNames: string[]; gpuDedicated: boolean; chassis: 'laptop' | 'desktop'; ramGb: number | null; netWired: boolean; darkos: boolean }
export interface HubRow { index: number; kind: 'tweak' | 'op' | 'registry' | 'service' | 'task' | 'permission' | 'page' | 'widget'; group: string; title: string; target: string; note: string; current: string | null; done: boolean; missing?: boolean }
export interface HubInspect {
  ok: boolean; error?: string; errors?: HubError[];
  pkg?: { id: string; version: string; type: 'module' | 'preset' | 'extension'; name: string; description: string; author: { github: string; name?: string }; tags: string[]; evidence: string[]; expects: { metric: string; direction: string }[] };
  risk?: 'low' | 'medium' | 'high'; applicable?: boolean; notFor?: string | null; rows?: HubRow[];
  skipped?: { index: number; reason: string; group: string; title: string; target: string }[];
  installed?: { version: string; installedAt: string } | null; hardware?: HubHardware | null; official?: boolean; findings?: ExtFinding[];
}
export interface ExtContribution { id: string; title: string | Record<string, string>; description?: string | Record<string, string>; icon?: string; entry: string; height?: number }
export interface HubInstalled { id: string; version: string; name: string | Record<string, string>; author: { github: string }; type: string; installedAt: string; risk: string; steps: number; source?: { hub?: string; tier?: string; version?: string; sha256?: string; dev?: string } | null; extension?: { pages: ExtContribution[]; widgets: ExtContribution[]; permissions: string[]; network: string[] } | null }
export interface ExtFinding { file: string; line: number; rule: string; severity: 'low' | 'medium' | 'high'; message: { pt: string; en: string } }
export type HubText = string | Record<string, string>;
export interface HubServer { url: string; official: boolean; trusted: boolean }
export interface HubCatalogItem { id: string; type: 'module' | 'preset' | 'extension'; name: HubText; description: HubText; author: { github: string; name?: string }; tags: string[]; version: string; tier: 'official' | 'verified' | 'community'; installs: number; risk: 'low' | 'medium' | 'high'; when: Record<string, unknown> | null; minApp: string | null; items: number; updatedAt: string; fits?: boolean; installedVersion?: string | null; rating?: { avg: number; count: number }; hype: number }
export interface HubCatalogDetail extends HubCatalogItem { owner: string; evidence: string[]; expects: { metric: string; direction: string }[]; versions: { version: string; sha256: string; risk: string; createdAt: string }[]; rows: Record<string, { index: number; kind: string; group: string; title: string; target: string; note: string; via: string | null; if: Record<string, unknown> | null }[]> }
export interface HubMcpStatus { ok: boolean; enabled: boolean; running: boolean; url: string; token: string; configFile: string; bridge: string; error: string }
export type HubEvent = { type: 'extReload'; id: string } | { type: 'extDevError'; folder: string; error: string } | { type: 'open'; id: string } | { type: 'approval'; id: string; client: string; title: string; preview: HubInspect & { remote?: { hub: string; tier: string; version: string; sha256: string }; uninstall?: { id: string; version: string; steps: number } } } | { type: 'approvalClosed'; id: string };
export interface ConvertBasePayload { inputFiles: string[]; outputDir: string; outputFormat: string; jobId?: string }
export interface ConvertImagesPayload extends ConvertBasePayload { quality?: number; lossless?: boolean; width?: number; height?: number; keepMetadata?: boolean; ddsFormat?: string; srgb?: boolean; mipmaps?: boolean; hotspotX?: number; hotspotY?: number }
export interface ConvertMediaPayload extends ConvertBasePayload { codec?: 'auto' | 'h264' | 'hevc' | 'av1' | 'vp9'; quality?: 'fast' | 'balanced' | 'high'; maxHeight?: number; maxFps?: number; encoderPref?: 'auto' | 'gpu' | 'cpu'; copy?: 'auto' | 'never'; audioBitrate?: string; gifFps?: number; gifWidth?: number; responsive?: boolean }
export interface ConvertResult { inputFile: string; outputFile?: string; ok: boolean; error?: string; cancelled?: boolean; encoder?: string | null; hardware?: string | null; copy?: boolean; seconds?: number; bytes?: number | null; durationSec?: number; engine?: string; outputs?: string[] }
export interface ConvertProgress { jobId: string; kind: 'image' | 'media' | 'document'; index: number; total: number; inputFile: string; stage: 'probe' | 'encode' | 'done' | 'error' | 'cancelled'; percent: number | null; speed?: number | null; fps?: number | null; encoder?: string | null; hardware?: string | null; copy?: boolean; finished?: number }
export interface ConverterCapabilities { ffmpeg: boolean; hwEncoders: string[]; gpuVendors: string[]; libreoffice: { available: boolean; bundled: boolean }; texconv: boolean; raw: boolean; cpuThreads: number; imageInputs: string[]; imageOutputs: string[]; ddsFormats: string[]; mediaOutputs: string[]; docInputs: string[] }
export type LowLatencyMode = 'off' | 'antilag' | 'reflex'
export interface LowLatencyLayerStatus { ok: boolean; mode: LowLatencyMode; bundled: boolean; installed: boolean; registered: boolean; upToDate: boolean; installDir: string; gpus: { name: string; vendor: 'nvidia' | 'amd' | 'intel' | 'other' }[]; recommendation: 'useful' | 'nativeNvidia' | 'none' }
type HubInstallResult ={ ok: boolean; error?: string; errors?: HubError[]; id?: string; applied?: number; skipped?: number; missingTasks?: string[]; notes?: string[]; requiresReboot?: boolean };
export type KgResult<T> = { ok: boolean; status?: number; error?: string } & T;
export interface KgStatus { asfOnline: boolean; capacity: number | null; used: number; soldOut: boolean }
export interface KgPlan { id: string; kind: 'HOURS' | 'CARDS' | 'UNLIMITED'; name: string; priceCents: number; slots: number; days: number; hours?: number; summary: string; features: string[]; highlight?: boolean }
export interface KgMe { id: string; name: string; email: string; isAdmin: boolean; hasCpf: boolean }
export interface KgGame { id: number; name: string; image: string }
export interface KgAccount {
  id: string; steamLogin: string; nickname: string | null; avatar: string | null; profileUrl: string | null;
  state: 'offline' | 'paused' | 'expired' | 'missing' | 'needs_password' | 'needs_email_code' | 'needs_app_code' | 'online' | 'connecting' | 'stopped';
  playingElsewhere: boolean; games: number[]; farmCards: boolean; invisible: boolean; customGame: string | null; lastOnlineAt: string | null;
  cards: { farming: { appId: number; name: string; cardsRemaining: number; hoursPlayed: number }[]; gamesLeft: number; cardsLeft: number; timeRemaining: string; paused: boolean } | null;
}
export interface KgEntitlement { id: string; planId: string; name: string; kind: KgPlan['kind']; slots: number; active: boolean; expiresAt: string; minutesTotal: number; minutesUsed: number; accounts: KgAccount[] }
export interface KgDashboard { asfOnline: boolean; plans: KgEntitlement[] }
export interface KgLoginAttempt { id: string; method: 'qr' | 'credentials'; state: 'waiting' | 'scanned' | 'done' | 'failed'; actions: string[]; qrUrl: string | null; qrDataUrl: string | null; error: string | null }

export interface RestoreComponent {
  id: string;
  group: 'media' | 'apps' | 'gaming' | 'system';
  kind: 'capability' | 'feature' | 'store' | 'special';
  label: string;
  isoSource?: boolean;
  state: 'installed' | 'missing' | 'unavailable' | 'unknown';
  detail: string | null;
}

export interface UsbState {
  ok: boolean; error?: string; ports?: UsbPort[]; elevated?: boolean; pendingReverts?: string[];
  history?: { name: string; instanceId: string; serial: string; firstAt: number | null; lastArrivalAt: number | null; lastRemovalAt: number | null; present: boolean }[];
  drives?: { letter: string; label: string; size: number; free: number }[];
  policies?: { storageBlocked: boolean; writeProtect: boolean; selectiveSuspend: boolean | null };
}

export type OvlStyle = Partial<Record<'color' | 'background' | 'fontFamily' | 'fontSize' | 'fontWeight' | 'padding' | 'margin' | 'borderRadius' | 'border' | 'textAlign' | 'opacity' | 'letterSpacing' | 'textShadow' | 'gap' | 'justifyContent', string>>;
export interface OvlItem { metric: string; decimals?: number; unit?: string; prefix?: string; color?: string; size?: number; warn?: number; bad?: number }
export type OvlWidget =
  | ({ id: string; type: 'metrics'; style: OvlStyle; hidden?: boolean; label: string; labelColor: string; items: OvlItem[] })
  | ({ id: string; type: 'value'; style: OvlStyle; hidden?: boolean; label: string; size: number } & OvlItem)
  | ({ id: string; type: 'graph'; style: OvlStyle; hidden?: boolean; title: string; series: { source: string; color: string }[]; height: number; width: number; fill: boolean; info: boolean; lineWidth: number; grid: boolean })
  | ({ id: string; type: 'bars'; style: OvlStyle; hidden?: boolean; title: string; height: number; color: string; warnColor: string; badColor: string })
  | ({ id: string; type: 'stats'; style: OvlStyle; hidden?: boolean; keys: string[]; columns: number })
  | ({ id: string; type: 'text'; style: OvlStyle; hidden?: boolean; text: string })
  | ({ id: string; type: 'separator'; style: OvlStyle; hidden?: boolean })
  | ({ id: string; type: 'spacer'; style: OvlStyle; hidden?: boolean; height: number });
export interface OvlTheme { fontFamily: string; fontSize: number; fontWeight: number; color: string; labelColor: string; unitColor: string; good: string; warn: string; bad: string; background: string; backgroundOpacity: number; border: string; radius: number; padding: number; gap: number; direction: 'column' | 'row'; textShadow: boolean }
export interface OvlLayout { version: 1; id: string; name: string; anchor: 'tl' | 'tc' | 'tr' | 'ml' | 'mr' | 'bl' | 'bc' | 'br'; offsetX: number; offsetY: number; scale: number; opacity: number; theme: OvlTheme; widgets: OvlWidget[]; css: string }
export interface OvlLayoutsState { ok: boolean; error?: string; active: string; layouts: OvlLayout[]; presets: Record<string, string>; metrics: { key: string; group: string; label: string; unit: string; decimals: number; kind?: 'measured' | 'derived' | 'estimated' | 'live' }[]; series: { key: string; label: string }[]; saved?: OvlLayout }
export interface OvlCanvas { id: string; kind: 'graph' | 'bars'; series?: { color: string; values: number[] }[]; values?: number[]; floor?: number; ceil?: number; height: number; width?: number; fill?: boolean; lineWidth?: number; grid?: boolean; colors?: string[] }
export interface OvlPreview { ok: boolean; error?: string; live: boolean; html: string; css: string; canvases: OvlCanvas[]; box: { anchor: string; offsetX: number; offsetY: number; scale: number; opacity: number } }
export interface OverlayDisplay { id: string; name: string; primary: boolean; width: number; height: number; hz: number | null }
export interface OverlaySettings { layout: 'compact' | 'advanced' | 'oc' | 'custom'; position: 'tl' | 'tc' | 'tr' | 'ml' | 'mr' | 'bl' | 'bc' | 'br'; offsetX: number; offsetY: number; monitor: string; scale: number; opacity: number; background: number; intervalMs: number; hotkey: string; metrics: string[]; logFolder: string;
  /** PSU, extra load and tariff for the power estimates */
  psuWatts: number; psuRating: 'white' | 'bronze' | 'silver' | 'gold' | 'platinum' | 'titanium' | 'custom'; psuCustom: number[]; extraWatts: number; tariff: number; hoursPerDay: number;
  /** Real PSU picked from the 80 PLUS catalog (kept only while psuWatts/psuCustom still match it), mains voltage, wall calibration. */
  psuModel?: PsuModelSel | null; mainsVoltage?: '115' | '230' | null; powerCal?: WallCalibration | null }
/** One certified unit from the 80 PLUS catalog (electron/services/overlay/psuCatalog.js). curve: efficiency % at 10/20/50/100 % load. */
export interface PsuCatalogEntry { id: string; brand: string; model: string; watts: number; rating: string; category: string; voltage: '115' | '230'; curve: number[]; approx10: boolean; certified: string | null; pdf: string | null }
export interface PsuCatalogGroup { key: string; brand: string; model: string; watts: number; variants: PsuCatalogEntry[]; pick: { id: string; fallback: boolean } | null }
export interface PsuSearchResult { ok: boolean; error?: string | null; detail?: string; results?: PsuCatalogGroup[]; total?: number; fetchedAt?: number | null; count?: number; stale?: boolean; source?: string; mains?: '115' | '230' | null }
export type PsuModelSel = Pick<PsuCatalogEntry, 'id' | 'brand' | 'model' | 'watts' | 'rating' | 'category' | 'voltage' | 'curve' | 'approx10' | 'certified'>;
export interface WallCalPoint { measW: number; wallW: number; std: number; spread: number }
export interface WallCalibration { at: number; hwId: string; extraW: number; effScale: number; points: { measW: number; wallW: number }[]; sigma: { extraW: number | null; effPct: number | null } }
export interface WallCalResult { ok: boolean; error?: string; extraW?: number; effScale?: number; effAt?: number[]; sigma?: { extraW: number; effPct: number }; points?: { measW: number; wallW: number }[]; saved?: boolean; settings?: OverlaySettings }
export interface OverlayFrameStats { fps: number | null; frameTimeMs: number | null; low1: number | null; low01: number | null; maxFrameTimeMs: number; gpuBusyMs: number | null; latencyMs: number | null; renderLatencyMs?: number | null; presentMode: string; graph: number[] }
/** One cost scenario: kWh and R$ per period (R$ is null when no tariff is set). */
export interface OverlayCost { kwhHour: number; kwhDay: number; kwhMonth: number; kwhYear: number; perHour: number | null; perDay: number | null; perMonth: number | null; perYear: number | null }
export interface OverlayDerived {
  settings: Pick<OverlaySettings, 'psuWatts' | 'psuRating' | 'psuCustom' | 'extraWatts' | 'tariff' | 'hoursPerDay'>;
  gpuW: number | null; cpuW: number | null;
  efficiency: { fpsPerWatt: number | null; fpsPerWattAvg: number | null; joulesPerFrame: number | null; joulesPerFrameAvg: number | null; fpsPerWattSystem: number | null };
  energy: { gpuKj: number | null; cpuKj: number | null; source: 'nvml' | 'integrated' | null; seconds: number };
  system: { dcW: number | null; loadPct: number | null; efficiency: number | null; acW: number | null; lossW: number | null; missing: string[]; partial: boolean; est: true; calibrated?: boolean; extraW?: number | null };
  /** Wall calibration status for the current hardware: applied, ignored because the GPU/CPU/PSU changed, or not checkable yet. */
  calibration?: { state: 'none' | 'applied' | 'mismatch' | 'unverified'; at: number | null; hwId: string | null; extraW: number | null; effScale: number | null; sigma: { extraW: number | null; effPct: number | null } | null };
  cost: { est: true; gpu: OverlayCost | null; cpuGpu: OverlayCost | null; withExtra: OverlayCost | null; wall: OverlayCost | null };
}
/** LibreHardwareMonitor + direct NVML + SMBIOS readings (electron/services/overlay/lhmModel.js). Null = not read / not exposed. */
export interface OverlayHw {
  gpu: { name: string; load: number | null; temp: number | null; hotspot: number | null; memJunction: number | null; clock: number | null; memClock: number | null; power: number | null; powerPct: number | null; voltage: number | null; fanRpm: number | null; fanPct: number | null; vramUsedMb: number | null; vramTotalMb: number | null; memCtrlLoad: number | null; videoEngineLoad: number | null; busLoad: number | null; vramPct: number | null; vramFreeMb: number | null; d3dDedicatedMb: number | null; d3dSharedMb: number | null; pcieRxBps: number | null; pcieTxBps: number | null; engines: Record<string, number>; rails?: OverlayRail[] | null; pcieSlot?: OverlayRail | null; railsW?: number | null; railsState?: 'ok' | 'no_rails' | 'unsupported' | 'disabled' | 'non_nvidia' | string } | null;
  cpu: { name: string; load: number | null; temp: number | null; clock: number | null; power: number | null; vcore: number | null } | null;
  ram: { usedGb: number | null; totalGb: number | null; load: number | null; effectiveMts?: number; ratedMts?: number | null; baseClockMhz?: number; type?: string | null; derived?: boolean } | null;
  nvml?: { energyJ: number | null; powerW: number | null; powerLimitW: number | null; enforcedLimitW: number | null; pcieGen: number | null; pcieWidth: number | null; pcieMaxGen: number | null; pcieMaxWidth: number | null; encoderPct: number | null; decoderPct: number | null; throttle: string[] | null; computeMemMb: number | null; computeProcs: number | null; graphicsMemMb: number | null };
  access: { admin: boolean; pawnio: boolean; cpuNeedsAdmin: boolean; cpuNeedsPawnio: boolean };
  /** Provenance per metric path ('gpu.temp', 'cpu.vcore', 'nvml.powerW', 'gpu.rails.16PIN0.v'). */
  prov?: Record<string, OverlayProv>;
}
/** One GPU input connector (NVIDIA NVAPI power monitor). A connector the card does not sense has no entry. */
export interface OverlayRail { id: 'PCIE' | '16PIN0' | '8PIN0' | '8PIN1' | '6PIN0' | '6PIN1'; w: number | null; v: number | null; a: number | null; bad?: string }
export type OverlayProvReason = 'needs_admin' | 'needs_pawnio' | 'not_exposed' | 'sentinel' | 'non_nvidia';
export type OverlayProv =
  | { kind: 'measured'; source: 'lhm' | 'nvml' | 'nvapi' | 'system'; sensor?: string }
  | { kind: 'derived'; source: string; basis?: string }
  | { kind: 'estimated'; source?: string }
  | { kind: 'unavailable'; reason: OverlayProvReason; state?: string };
export interface OverlayPower { ok: boolean; at: number; gaming: boolean; hw: OverlayHw | null; derived: OverlayDerived | null }
export interface OverlayStatus {
  ok: boolean; error?: string | null; visible?: boolean; settings?: OverlaySettings; target?: { pid: number; name: string } | null; mode?: 'foreground' | 'fixed';
  capturing?: boolean; presentMonInstalled?: boolean; stats?: OverlayFrameStats | null; displays?: OverlayDisplay[]; displayId?: string | null;
  lastSession?: { name: string; frames: number; seconds: number; avgFps: number; low1: number; low01: number; maxFrameTimeMs: number; at: number } | null;
}

export interface SaveSettings { backupRoot: string; keep: number; autoOnExit: boolean; custom: { name: string; paths: string[] }[] }
export interface SaveGame { name: string; installed: string; custom: boolean; files: number; bytes: number; registry: number; lastBackupAt: number | null; versions: number }
export interface SaveScan { ok: boolean; error?: string; games?: SaveGame[]; settings?: SaveSettings; manifestGames?: number }
export interface SaveVersion { id: string; game: string; at: number; label: string; bytes: number; groups: string[]; registry: { key: string; file: string }[] }

export interface MaintTask {
  enabled: boolean;
  enabledAt: number | null;
  freq: 'daily' | 'weekly' | 'monthly';
  time: string;
  weekday: number;
  day: number;
  options: Record<string, unknown>;
  lastRunAt: number | null;
  nextRunAt: number | null;
}

export interface MaintHistoryEntry {
  id: string;
  at: number;
  ms: number;
  ok: boolean;
  manual: boolean;
  error?: string;
  summary?: Record<string, unknown>;
}

export interface MaintState {
  ok: boolean;
  error?: string;
  tasks: Record<string, MaintTask>;
  history: MaintHistoryEntry[];
  running: string | null;
}

export interface BenchRun {
  id: string;
  at: number;
  ms: number;
  label: string;
  quick: boolean;
  context: { powerPlan: string | null; onBattery: boolean; cpu: string | null; threads: number; ramGb: number; osBuild: string; backgroundCpu: number };
  metrics: Record<string, { median: number; noise: number; samples: number[] }>;
}

export interface GpuBenchRun {
  id: string;
  at: number;
  label: string;
  quick: boolean;
  sceneVersion: number;
  status: 'local' | 'verified' | 'review' | 'rejected';
  flags: string[];
  score: { raster: number; rt: number | null; total: number | null };
  stats: { raster: GpuBenchStats; rt?: GpuBenchStats };
  /** Driver settings away from their default ('driver_texture_quality', ...), or ['driver_unaudited']. */
  driver?: string[];
  gpu: { name: string; vendorId: number; deviceId: number; vramMb: number; driver: string; dxr: boolean };
  sensors: { samples: number; gpuClockAvg: number | null; gpuClockMax: number | null; gpuTempAvg: number | null; gpuTempMax: number | null; gpuPowerAvg: number | null; gpuLoadAvg: number | null };
}

export interface GpuStressLoop { index: number; test: string; fps: number; low1: number; clock: number | null; tempMax: number | null; power: number | null; error: 'ids' | 'image' | null }

export interface GpuStressRun {
  id: string;
  at: number;
  minutes: number;
  load: string;
  gpu: { name: string; driver: string; dxr: boolean };
  loops: GpuStressLoop[];
  summary: {
    verdict: 'pass' | 'fail' | 'inconclusive' | 'stopped' | 'cancelled'; reasons: string[]; stop: string | null; errors: number; tempLimit: number; planned: number; completed: number;
    stability: number | null; clockDrop: number | null; throttled: boolean; tempStart: number | null; tempMax: number | null; powerAvg: number | null; noTempSensor: boolean;
  };
}

export interface GpuStressEvent { type: 'stress'; phase: 'warm' | 'run'; test: string; loop: number; total: number; data?: GpuStressLoop }

export interface GpuRankRow { rank: number; runId: string; login: string; gpu: string; score: number }

export interface GpuBenchStats { frames: number; fps: number; avgMs: number; low1: number }

export interface GpuBenchProgress { type: 'progress'; phase: 'warm' | 'run' | 'proof' | 'finish'; test: string; index: number; total: number }

export interface StartupItem {
  id: string;
  kind: 'run' | 'folder' | 'task' | 'service';
  name: string;
  key: string;
  command: string;
  exe: string;
  scope: 'user' | 'machine';
  location: string;
  hive: string | null;
  sub: string | null;
  taskPath: string | null;
  microsoft: boolean;
  state: string | null;
  enabled: boolean;
  disabledAt: number | null;
  impact: { lastMs: number | null; avgMs: number; count: number; lastAt: number } | null;
  sensitive: 'security' | 'system' | null;
  needsAdmin: boolean;
}

export interface DownloadItem {
  id: string;
  url: string;
  fileName: string;
  dir: string | null;
  filePath: string | null;
  size: number;
  downloaded: number;
  status: 'queued' | 'downloading' | 'paused' | 'completed' | 'error' | 'canceled';
  error: string | null;
  resumable: boolean;
  connections: number;
  speedLimitKBps: number;
  speedBps: number;
  etaSeconds: number | null;
  created: number;
  completedAt: number | null;
  segments: number[];
  hasSha256: boolean;
}

export interface DownloadSettings {
  downloadDir: string;
  maxConcurrent: number;
  defaultConnections: number;
  maxConnections: number;
  globalSpeedLimitKBps: number;
  retries: number;
  organizeByCategory: boolean;
  schedule: { enabled: boolean; start: string; stop: string };
}

/** PowerShell Tools: result of a catalog tool run (table rows, text output, generated file or hosts file). */
export interface PsToolResult {
  ok: boolean;
  error?: string;
  errors?: Record<string, string>;
  needsConfirmation?: boolean;
  preview?: string;
  admin?: boolean;
  mutating?: boolean;
  tool?: string;
  kind?: 'table' | 'text' | 'file' | 'hosts';
  rows?: Array<Record<string, unknown>>;
  raw?: string;
  text?: string;
  code?: number;
  file?: string;
  durationMs?: number;
  path?: string;
  content?: string;
  entries?: Array<{ line: number; ip: string; hosts: string; comment: string; enabled: boolean }>;
  backups?: string[];
}

export interface PsSnippet {
  id: string;
  name: string;
  script: string;
  elevated: boolean;
  updatedAt: string;
}

export interface DriverDevice {
  instanceId: string;
  name: string;
  cls: string;
  code: number;
  reason: 'noDriver' | 'driverError' | 'restart' | 'genericGpu' | null;
  isDisplay: boolean;
  isGpu: boolean;
  vendor: string | null;
  pci: { ven: string; dev: string; subsys: string } | null;
  boardPartner: string | null;
  driverVersion: string;
  hardwareIds: string[];
  compatibleIds: string[];
}

export interface DriverPlanItem {
  id: string;
  source: 'wu' | 'vendor' | 'catalog';
  vendor?: string;
  title: string;
  device: string;
  driverClass?: string;
  manufacturer?: string;
  version: string;
  installedVersion?: string;
  date: string;
  sizeBytes: number;
  silent: boolean;
  fixes: string[];
  recommended: boolean;
  alternative: boolean;
  updateAvailable?: boolean;
}

export interface DriverFindResult {
  ok: boolean;
  error?: string;
  devices?: DriverDevice[];
  missing?: DriverDevice[];
  gpus?: DriverDevice[];
  wu?: {
    ok: boolean; error: string; kind: string; needsUnlock: boolean; blockers: string[]; count: number;
    serviceStatus: string; serviceStart: number; excludeDrivers: boolean; noInternetLocations: boolean; wsus: boolean;
  };
  vendorLookups?: Array<{ vendor: string; deviceId: string; ok: boolean; error: string; version: string }>;
  /** Microsoft Update Catalog lookups for the devices Windows Update and the vendors left without a driver. */
  catalog?: { searched: number; found: number; error: string };
  items?: DriverPlanItem[];
  recommended?: string[];
  uncovered?: string[];
}

export interface DriverInstallEvent {
  id: string;
  status: 'start' | 'downloading' | 'installing' | 'verifying' | 'ok' | 'reboot' | 'failed' | 'skipped' | 'launched' | 'info';
  detail: string;
  received?: number;
  total?: number;
  reused?: boolean;
}

export interface CameraState {
  ok: boolean;
  error?: string;
  devices?: Array<{ name: string; status: string; problem: string; cls: string }>;
  cameraApp?: boolean;
  issues?: string[];
}

export interface DevTraceEntry {
  id: number;
  channel: string;
  at: number;
  ms: number;
  ok: boolean;
  noisy: boolean;
  threw?: boolean;
  error?: string;
  args?: unknown;
  result?: unknown;
}

// ---------------------------------------------------------------- DarkHub Cleaner Core (cleaner:*)
export type CleanerResult<T> = ({ ok: true } & T) | { ok: false; code?: string; error: string };
export interface CleanerRule { dir: string; patterns: string[]; recurse: boolean; remove_self: boolean }
export interface CleanerTarget {
  id: string; name: string; category: string; source: 'builtin' | 'winapp2'; warning: string | null;
  /** Built-in target with no folder rules (the Recycle Bin is measured and emptied through the Shell API). */
  special?: 'recycle_bin';
  rules: CleanerRule[]; rejected: { rule: string; reason: string }[]; ignored_registry: number;
}
export interface CleanerTotals { files: number; bytes: number; locked: number; denied: number; protected: number; links: number }
export interface CleanerTargetResult extends CleanerTotals { id: string; name: string; sample: string[]; refused: { dir: string; reason: string }[] }
export interface CleanerRunResult { dry_run: boolean; shred: number; targets: CleanerTargetResult[]; total: CleanerTotals; unknown_ids: string[] }
export interface CleanerDb { browser: string; profile: string; path: string; bytes: number; status: 'ok' | 'vacuumed' | 'in_use' | 'corrupt' | 'error'; reclaimable?: number; after?: number; saved?: number; error?: string }
export interface CleanerVacuumResult { dry_run: boolean; databases: CleanerDb[]; total: { count: number; bytes: number; reclaimable: number; saved: number; in_use: number } }
export interface CleanerFinding { id: string; kind: 'shared_dll' | 'app_path' | 'run' | 'startup_approved' | 'startup_folder'; hive: string; key: string; value: string | null; data: string; missing: string }
export interface CleanerRegCleanResult { dry_run: boolean; findings: CleanerFinding[]; stale: number; removed: number; backup?: string; removed_ids?: string[]; failed?: { id: string; error: string }[] }
export interface CleanerDefinitions { installed: boolean; version?: string; sections?: number; bytes?: number; sha256?: string; downloadedAt?: string; url?: string }

// ---------------------------------------------------------------- Disk Studio & Rescue (recovery:*)
export type RescueResult<T> = ({ ok: true } & T) | { ok: false; code?: string; error: string };
export interface RescueDrive {
  index: number; path: string; model: string; serial: string; bus: string; revision?: string; removable: boolean;
  size: number; sector_size: number; physical_sector_size: number; media_type: string; is_system: boolean;
  volumes: { volume: string; mount_points: string[]; offset: number; length: number }[];
}
export interface RescueLayoutItem {
  kind: 'ntfs' | 'fat' | 'ext' | 'raw' | 'unallocated'; index?: number; start_lba: number; sectors: number; size: number;
  fs?: string; label?: string; type_name?: string; type_id?: string; name?: string; boot?: boolean; beyond_disk?: boolean;
}
export interface PartitionEntry {
  number: number | null; offset: number; size: number; guid?: string; isLogical?: boolean; role: 'esp' | 'msr' | 'recovery' | 'basic' | 'dynamic' | 'spaces' | 'linux' | 'extended' | 'unknown';
  letter: string | null; mountPaths: string[]; isBoot: boolean; isSystem: boolean; isActive: boolean; isHidden: boolean;
  fileSystem: string | null; label: string; free: number | null; volumePath: string | null;
  bitlocker: 'on' | 'off' | 'unknown' | 'none'; hasPagefile: boolean; isWindows: boolean;
}
export interface PartitionDisk {
  number: number; name: string; serial: string; uniqueId: string; guid?: string; bus: string; style: string; size: number; sectorSize: number;
  isBoot: boolean; isSystem: boolean; isOffline: boolean; isReadOnly: boolean; isClustered: boolean;
  partitions: PartitionEntry[]; free: { offset: number; size: number }[];
}
export type PartitionFs = 'NTFS' | 'exFAT' | 'FAT32';
export type PartitionRequest =
  | { op: 'init'; disk: number }
  | { op: 'create'; disk: number; offset: number; size: number; fs: PartitionFs; label?: string; letter?: string | null }
  | { op: 'delete'; disk: number; partition: number }
  | { op: 'resize'; disk: number; partition: number; newSize: number }
  | { op: 'format'; disk: number; partition: number; fs: PartitionFs; label?: string; full?: boolean }
  | { op: 'letter'; disk: number; partition: number; letter: string };
export interface PartitionPlan {
  planId: string | null; op: PartitionRequest['op']; diskName: string; before: PartitionDisk; after: PartitionDisk;
  blockers: string[]; warnings: string[]; dataLoss: boolean; limits: { min: number; max: number } | null;
}
export interface PartitionApplyResult {
  ok: boolean; code?: string; error?: string; blockers?: string[]; written?: boolean | null;
  backupFile?: string | null; partition?: number | null; disk?: PartitionDisk | null; mismatches?: string[];
}
export interface RescueGptCopy { present: boolean; lba: number; valid?: boolean; header_crc_ok?: boolean; entries_crc_ok?: boolean; alternate_lba?: number; last_usable?: number; num_entries?: number; disk_guid?: string }
export interface RescueInspect {
  target: string; size: number; sector_size: number; total_sectors: number; scheme: 'gpt' | 'mbr' | 'none';
  mbr: { signature_ok: boolean; disk_signature: string; boot_code_present: boolean; entries: { slot: number; boot: boolean; type: string; type_name: string; lba_start: number; sectors: number }[] };
  gpt: { primary: RescueGptCopy; backup: RescueGptCopy };
  layout: RescueLayoutItem[]; problems: string[];
}
export interface RescueSector {
  target: string; lba: number; requested_lba: number; count: number; total_sectors: number; sector_size: number; raw_hex: string;
  rows: { offset: number; hex: string; ascii: string }[];
  decoded: {
    signature_55aa: boolean; oem_id: string;
    mbr_entries: { slot: number; boot_flag: boolean; type: string; type_name: string; lba_start: number; sectors: number }[];
    vbr: { fs: string; sectors: number; label: string } | null;
    gpt_header: { my_lba: number; alternate_lba: number; entries_lba: number; num_entries: number; crc_ok: boolean; disk_guid: string } | null;
  };
}
export interface RescuePlanWrite { lba: number; sectors: number; what: string; changed_bytes: number; before_hex: string; after_hex: string }
export interface RescuePlanResult { dry_run: boolean; plan: { writes: RescuePlanWrite[]; notes: string[] }; result?: { applied: number; backup_file: string; backup_bytes: number } }
export interface RescueVolumeHit { fs: string; start_lba: number; sectors: number; size: number; label: string; sources: string[] }
export interface RescueCloneResult {
  dry_run?: boolean; bytes: number; total?: number; target_bytes?: number; cancelled?: boolean; source_sha256?: string; target_sha256?: string;
  verified?: boolean; bad_sectors?: number; seconds?: number; gpt_resized?: string[]; warnings?: string[];
}
export interface RescueSurface { bytes_tested: number; complete: boolean; blocks: number; slow: number; very_slow: number; bad: number; max_latency_ms: number; map: string; seconds: number }
export interface RescueSmart {
  number: number; model: string; health: string; operational: string; mediaType: string; bus: string;
  temperature?: number | null; temperatureMax?: number | null; wear?: number | null; powerOnHours?: number | null;
  readErrorsTotal?: number | null; readErrorsUncorrected?: number | null; writeErrorsTotal?: number | null; writeErrorsUncorrected?: number | null;
}
export interface RescueCarvedFile { type: string; offset: number; lba: number; size: number; path: string; damaged: boolean }
export interface RescueCarveResult { out_dir: string; total_files: number; total_bytes: number; by_type: Record<string, number>; files: RescueCarvedFile[]; cancelled: boolean; bad_sectors: number; seconds: number }
export type RescueEvent =
  | { kind: string; event: 'progress'; phase: string; bytes: number; total: number; percent: number; speed_bps: number; eta_s: number; files?: number; found?: number; bad_sectors?: number; slow?: number; very_slow?: number; bad?: number; map?: string | null }
  | { kind: string; event: 'found'; file: RescueCarvedFile };

// ---------- DarkHub SSH (electron/ipc/sshIpc.js) ----------
export type SshResult<T = {}> = ({ ok: true } & T) | { ok: false; code: string; error: string; isDir?: boolean; deleted?: boolean; mtimeMs?: number; size?: number };
export type SshOsIcon = 'linux' | 'ubuntu' | 'debian' | 'arch' | 'redhat' | 'windows' | 'macos' | 'freebsd' | 'network' | 'custom';
export interface SshGroup { id: string; parentId: string | null; name: string; icon: string; color: string; sortOrder: number; createdAt: string; updatedAt: string }
export interface SshHost {
  id: string; groupId: string | null; label: string; hostname: string; port: number; username: string; osIcon: SshOsIcon;
  credentialId: string | null; jumpHostId: string | null; startupSnippetId: string | null; themeId: string; charset: string;
  keepaliveIntervalMs: number; logSession: boolean; agentForward: boolean; tags: string[]; lastConnectedAt: string | null; createdAt: string; updatedAt: string;
}
export type SshHostInput = Partial<Omit<SshHost, 'createdAt' | 'updatedAt' | 'lastConnectedAt'>> & { hostname: string };
export type SshCredentialKind = 'password' | 'ssh_key' | 'agent';
/** Public projection: secrets never leave the main process. */
export interface SshCredentialSummary {
  id: string; label: string; kind: SshCredentialKind; username: string; algorithm: 'ed25519' | 'rsa-4096' | 'rsa-2048' | 'ecdsa' | null;
  publicKey: string | null; fingerprintSha256: string | null; hasSecret: boolean; hasPassphrase: boolean; createdAt: string; updatedAt: string;
}
export interface SshCredentialInput { id?: string; label: string; kind: SshCredentialKind; username?: string; secret?: string; privateKey?: string; passphrase?: string }
export interface SshKnownHost { id: string; hostname: string; port: number; keyType: string; fingerprintSha256: string; publicKeyB64: string; trustedAt: string; lastSeenAt: string }
export interface SshSnippetArg { name: string; label: string; default: string; raw: boolean }
export interface SshSnippet { id: string; packageId: string | null; name: string; body: string; argsSchema: SshSnippetArg[]; tags: string[]; runOnConnect: boolean; createdAt: string; updatedAt: string }
export interface SshSnippetPackage { id: string; name: string; description: string; icon: string; createdAt: string; updatedAt: string }
export type SshTunnelKind = 'local' | 'remote' | 'dynamic';
export interface SshTunnelRuntime { tunnelId: string; status: 'stopped' | 'starting' | 'active' | 'error'; activeConnections: number; bytesIn: number; bytesOut: number; boundPort?: number | null; error?: string }
export interface SshTunnel {
  id: string; hostId: string; label: string; kind: SshTunnelKind; bindAddress: string; bindPort: number; targetHost: string | null; targetPort: number | null;
  autoStart: boolean; createdAt: string; updatedAt: string; runtime?: SshTunnelRuntime;
}
export interface SshSessionLog { id: string; hostId: string | null; hostSnapshot: string; startedAt: string; endedAt: string | null; status: string; errorCode: string | null; logFilePath: string | null }
export interface SshTerminalSettings {
  fontSize: number; fontFamily: string; lineHeight: number; cursorStyle: 'block' | 'bar' | 'underline'; cursorBlink: boolean; scrollback: number;
  copyOnSelect: boolean; rightClickPaste: boolean; bell: boolean; confirmClose: boolean; defaultThemeId: string; logByDefault: boolean;
  /** 'classic' = keys go to the server (Ctrl+C interrupts); 'simple' = Notepad/VS Code shortcuts. */
  keyMode: 'classic' | 'simple'; commandBox: boolean; confirmPaste: boolean;
}
export interface SshAuthPrompt { requestId: string; ownerId: string; hostId: string; hostLabel: string; hostname: string; name: string; instructions: string; prompts: { prompt: string; echo: boolean }[] }
export interface SshWatchEvent { watchId: string; sftpId: string; remotePath: string; localPath: string; status: 'watching' | 'uploading' | 'uploaded' | 'error' | 'stopped'; error?: string; at?: number; reason?: string }
export interface SshTextFile { path: string; content: string; encoding: 'utf-8' | 'latin1'; eol: 'lf' | 'crlf'; bom: boolean; size: number; mtimeMs: number; mode: number; readOnly: boolean }
export interface SshFileStat { path: string; type: 'file' | 'dir' | 'link'; size: number; mode: number; mtimeMs: number; atimeMs: number; uid?: number; gid?: number; linkTarget?: string | null }
export interface SshSerialOptions { port: string; baud: number; dataBits?: 5 | 6 | 7 | 8; parity?: 'None' | 'Odd' | 'Even' | 'Mark' | 'Space'; stopBits?: 'One' | 'OnePointFive' | 'Two'; flow?: 'None' | 'XOnXOff' | 'RequestToSend' | 'RequestToSendXOnXOff'; newline?: 'cr' | 'lf' | 'crlf'; localEcho?: boolean }
export interface SshHostKeyPrompt {
  requestId: string; ownerId: string; hostId: string; hostLabel: string; hostname: string; port: number; keyType: string;
  fingerprintSha256: string; publicKeyB64: string; status: 'unknown' | 'mismatch'; knownFingerprint: string | null;
}
export interface SshVaultState {
  groups: SshGroup[]; hosts: SshHost[]; credentials: SshCredentialSummary[]; knownHosts: SshKnownHost[]; packages: SshSnippetPackage[];
  snippets: SshSnippet[]; tunnels: SshTunnel[]; sessionLogs: SshSessionLog[]; sessions: { sessionId: string; hostId: string; status: string; logging: boolean; logFile: string | null }[];
  pendingHostKeys: SshHostKeyPrompt[]; keyProtection: 'dpapi' | 'none';
  pendingAuth: SshAuthPrompt[]; watches: { watchId: string; sftpId: string; remotePath: string; localPath: string }[]; logsDir: string;
  settings: { terminal: SshTerminalSettings };
}
export interface SshFileEntry { name: string; path: string; type: 'file' | 'dir' | 'link'; size: number; mtimeMs: number; mode: number; permissions: string; linkTarget?: 'dir' | 'file' | 'broken' }
export interface SshDirListing { path: string; parent: string | null; entries: SshFileEntry[]; drives?: string[] }
export interface SshTransferProgress {
  transferId: string; sftpId: string; direction: 'upload' | 'download'; transferredBytes: number; totalBytes: number; speedBps: number; status: 'running' | 'done' | 'failed' | 'cancelled'; error?: string;
  isDir?: boolean; filesDone?: number; filesTotal?: number; filesSkipped?: number; currentFile?: string | null;
}
export interface SshSessionStatusEvent { sessionId: string; status: 'connecting' | 'connected' | 'closed' | 'error' | 'auth_failed' | 'hostkey_rejected'; error?: string; code?: string; hostId?: string }
export interface SshEventMap {
  'ssh:session:data': { sessionId: string; data: string };
  'ssh:session:status': SshSessionStatusEvent;
  'ssh:sftp:progress': SshTransferProgress;
  'ssh:tunnel:status': SshTunnelRuntime;
  'ssh:hostkey:prompt': SshHostKeyPrompt;
  'ssh:hostkey:resolved': { requestId: string; accepted: boolean };
  'ssh:auth:prompt': SshAuthPrompt;
  'ssh:auth:resolved': { requestId: string };
  'ssh:sftp:watch': SshWatchEvent;
}

export interface DarkHubAPI {
  darkos: import('./types/darkos').DarkOSAPI;
  hardware: {
    onUpdate: (callback: (data: any) => void) => () => void;
    startPolling: () => Promise<{ ok: boolean; activeConsumers?: number }>;
    stopPolling: () => Promise<{ ok: boolean; activeConsumers?: number }>;
  };
  system: {
    getInfo: () => Promise<any>;
    getMetrics: () => Promise<any>;
    getGraphics: () => Promise<any>;
    getBios: () => Promise<any>;
    getTemperatures: () => Promise<any>;
    getLatency: (payload?: any) => Promise<any>;
    getNetwork: () => Promise<any>;
    getStorage: () => Promise<any>;
    getJunkEstimate: (payload?: any) => Promise<any>;
    getSnapshot: () => Promise<any>;
    getAdvancedHardware: () => Promise<any>;
    getDeepHardwareInfo: (forceRefresh?: boolean) => Promise<any>;
    getDeepCategory: (category: string, forceRefresh?: boolean) => Promise<any>;
    enableProcessTracking: (enabled: boolean) => Promise<{ ok: boolean; error?: string }>;
    runBenchmark: () => Promise<any>;
    getMemory: () => Promise<{ ok: boolean; total: number; used: number; available: number }>;
    getLiveStats: () => Promise<{ ok: boolean; processes?: number; servicesRunning?: number; servicesTotal?: number; cpuPercent?: number; memUsedMb?: number; memTotalMb?: number; memPercent?: number; uptimeSec?: number; error?: string }>;
  };
  app: {
    getAbout: () => Promise<any>;
    getResourceUsage: () => Promise<
      | { ok: true; totalCpuPercent: number; totalWorkingSetMb: number; processes: Array<{ pid: number; type: string; name: string; cpuPercent: number; workingSetMb: number }> }
      | { ok: false; error: string }
    >;
  };
  downloads: {
    list: () => Promise<{ ok: boolean; items?: DownloadItem[]; settings?: DownloadSettings; error?: string }>;
    add: (payload: { url: string; fileName?: string; dir?: string; connections?: number; speedLimitKBps?: number; sha256?: string; referer?: string; startNow?: boolean }) => Promise<{ ok: boolean; id?: string; error?: string }>;
    pause: (id: string) => Promise<{ ok: boolean; error?: string }>;
    resume: (id: string) => Promise<{ ok: boolean; error?: string }>;
    pauseAll: () => Promise<{ ok: boolean }>;
    resumeAll: () => Promise<{ ok: boolean }>;
    cancel: (id: string, deleteFiles?: boolean) => Promise<{ ok: boolean; error?: string }>;
    remove: (id: string, deleteFile?: boolean) => Promise<{ ok: boolean; error?: string }>;
    clearFinished: () => Promise<{ ok: boolean }>;
    getSettings: () => Promise<{ ok: boolean; settings?: DownloadSettings }>;
    setSettings: (patch: Partial<DownloadSettings>) => Promise<{ ok: boolean; settings?: DownloadSettings; error?: string }>;
    showInFolder: (id: string) => Promise<{ ok: boolean; error?: string }>;
    chooseDir: () => Promise<{ ok: boolean; dir?: string; canceled?: boolean }>;
    onUpdate: (cb: (items: DownloadItem[]) => void) => () => void;
  };
  pge: {
    openPortable: () => Promise<any>;
  };
  settings: {
    getConfig: () => Promise<any>;
    updateLiveServices: (payload: {
      latencyGuardian?: boolean;
      overlay?: boolean;
      autoClicker?: boolean;
    }) => Promise<any>;
    updateWindowBehavior: (payload: {
      closeToTray: boolean;
    }) => Promise<any>;
    updateStartupBehavior: (payload: {
      openAtLogin: boolean;
      openAsHidden?: boolean;
    }) => Promise<any>;
  };
  injector: {
    inject: (payload: { processName: string; dllPath: string }) => Promise<{ ok: boolean; message?: string; error?: string }>;
  };
    optimizer: {
    listOperations: () => Promise<any>;
    checkOperationsStatus: () => Promise<any>;
    listProfiles: () => Promise<any>;
    checkIsAdmin: () => Promise<boolean>;
    createRestorePoint: () => Promise<any>;
    getAuditLog: (payload?: { limit?: number }) => Promise<{ ok: boolean; entries: any[]; error?: string }>;
    analyze: (payload: any) => Promise<any>;
    run: (payload: { operationIds: string[]; options?: { concurrency?: number } }) => Promise<any>;
    runRoutine: (routineId: string) => Promise<any>;
    dnsBenchmark: (payload?: any) => Promise<any>;
    getDnsState: () => Promise<any>;
    applyDns: (payload: any) => Promise<any>;
    undoDns: (payload: any) => Promise<any>;
    onRunEvent: (callback: (payload: any) => void) => () => void;
    listBloatware: () => Promise<any>;
    removeSelectedBloatware: (payload: { appIds: string[] } | string[]) => Promise<any>;
    applyTweak: (id: 'optimize-ram' | 'clean-temp' | 'repair-windows') => Promise<any>;
    getRunningProcesses: () => Promise<any>;
    setProcessPriority: (payload: {pid: number, priority: string}) => Promise<any>;
    getGpuPreferences: () => Promise<{ ok: boolean; preferences?: Array<{ appPath: string; appName: string; preference: string; rawValue: string }>; error?: string }>;
    setGpuPreference: (payload: { appPath: string; preference: 'high_performance' | 'power_saving' | 'default' }) => Promise<{ ok: boolean; msg?: string; error?: string }>;
    removeGpuPreference: (payload: { appPath: string }) => Promise<{ ok: boolean; msg?: string; error?: string }>;
    getGpuInfo: () => Promise<{ ok: boolean; controllers?: Array<{ model: string; vendor: string; vram: number; bus: string; isDedicated: boolean }>; error?: string }>;
    getHagsStatus: () => Promise<{ ok: boolean; enabled: boolean; value: string; error?: string }>;
    setHagsStatus: (payload: { enabled: boolean }) => Promise<{ ok: boolean; msg?: string; error?: string }>;
    revertHags: () => Promise<{ ok: boolean; msg?: string; error?: string }>;
    deepTweaksList: () => Promise<any>;
    deepTweaksStatus: () => Promise<{ ok: boolean; status: Record<string, boolean> }>;
    deepTweaksAnalyze: (payload: { tweakIds: string[] }) => Promise<any>;
    deepTweaksApply: (payload: { tweakIds: string[] }) => Promise<any>;
    deepTweaksRevert: (payload: { tweakIds: string[] }) => Promise<any>;
    deepTweaksUndo: (payload: { tweakIds?: string[]; undoToken?: string }) => Promise<any>;
    setDnsServers: (payload: { primary: string; secondary: string }) => Promise<any>;
    getStartupItems: () => Promise<any>;
    disableStartupItem: (payload: {name: string, type: string, path: string}) => Promise<any>;
    getServices: () => Promise<any>;
    disableService: (name: string) => Promise<any>;
    getInstalledPrograms: () => Promise<{ ok: boolean; programs?: Array<{ name: string; version: string; publisher: string; installDate: string; installLocation: string; uninstallString: string; isQuiet: boolean }>; error?: string }>;
    uninstallProgram: (uninstallString: string) => Promise<any>;
    uninstallProgramWithLeftovers: (payload: { name: string; uninstallString: string; installLocation?: string; publisher?: string }) => Promise<{ ok: boolean; msg?: string; leftoversRemoved?: number; error?: string }>;
    advancedNetworkApply: () => Promise<{ ok: boolean; msg?: string; error?: string }>;
    advancedNetworkRevert: () => Promise<{ ok: boolean; msg?: string; error?: string }>;
    globalRecommendedTweaks: () => Promise<any>;
    getDefenderControlStatus: () => Promise<any>;
    applyDefenderControl: (payload: { action: 'disable' | 'enable' | 'check' }) => Promise<any>;
    restoreImageDefender: () => Promise<any>;
    openTamperSettings: () => Promise<any>;
    applyMsiMode: () => Promise<any>;
    applyExtremeKernelMod: () => Promise<any>;
    revertExtremeKernelMod: () => Promise<any>;
    revertServicesTweak: () => Promise<any>;
    applyExtremeNetworkMod: () => Promise<any>;
    applyCpuUnpark: () => Promise<any>;
  };
  dialog: {
    selectFiles: (options: any) => Promise<{ canceled: boolean; filePaths: string[]; ok: boolean; files: string[] }>;
    selectFolder: (options: any) => Promise<any>;
    saveFile: (options: any) => Promise<any>;
    grantDroppedFiles: (files: FileList | File[]) => Promise<{ ok: boolean; granted?: string[]; error?: string }>;
    pathsForDroppedFiles: (files: FileList | File[]) => string[];
  };
  files: {
    convertImages: (payload: ConvertImagesPayload) => Promise<ConvertResult[]>;
    convertMedia: (payload: ConvertMediaPayload) => Promise<ConvertResult[]>;
    checkLibreOffice: () => Promise<{ ok: boolean; soffice: string | null; bundled: boolean }>;
    convertDocuments: (payload: ConvertBasePayload) => Promise<ConvertResult[]>;
    cancelConvert: (jobId: string) => Promise<{ ok: boolean; error?: string }>;
    converterCapabilities: () => Promise<ConverterCapabilities>;
    docTargets: (exts: string[]) => Promise<{ outputs: string[] }>;
    onConvertProgress: (callback: (info: ConvertProgress) => void) => () => void;
    /** extract returns one result per archive. */
    archiveOperation: (payload: any) => Promise<{ ok: boolean; error?: string; outputArchive?: string; extractDir?: string; results?: ConvertResult[] }>;
  };
  youtube: {
    getVideoInfo: (payload: { url: string; cookiesPath?: string | null; cookiesFromBrowser?: string; client?: string }) => Promise<{ ok: true; info: YoutubeInfo } | YoutubeFailure>;
    /** count = files saved; failed > 0 = part of a playlist could not be downloaded. */
    download: (payload: Record<string, unknown>) => Promise<{ ok: true; count: number; failed: number; existing?: number; code?: string; detail?: string } | { ok: false; canceled: true; count: number } | YoutubeFailure>;
    cancel: () => Promise<{ ok: boolean; stopped?: boolean }>;
    /** yt-dlp version; update: true looks for a newer one now (it is also checked twice a day). */
    engine: (payload?: { update?: boolean }) => Promise<{ ok: true; version: string | null; checkedAt: number | null } | YoutubeFailure>;
    /** Opens the folder with the last downloaded file selected. */
    showLast: () => Promise<{ ok: boolean; code?: string }>;
    onProgress: (callback: (data: YoutubeProgress) => void) => () => void;
  };
  ocr: {
    extractText: (payload: any) => Promise<any>;
  };
  /** USB ports: devices per port, turn off/on, storage policies, safe eject, history. */
  usb: {
    list: () => Promise<UsbState>;
    setDeviceEnabled: (payload: { device: Pick<UsbPort, 'instanceId' | 'name' | 'kind'>; enabled: boolean }) => Promise<{ ok: boolean; error?: string; revertInMs?: number }>;
    keepDisabled: (payload: { instanceId: string }) => Promise<{ ok: boolean }>;
    setStorageBlocked: (payload: { on: boolean }) => Promise<{ ok: boolean; error?: string }>;
    setWriteProtect: (payload: { on: boolean }) => Promise<{ ok: boolean; error?: string }>;
    setSelectiveSuspend: (payload: { on: boolean }) => Promise<{ ok: boolean; error?: string }>;
    eject: (payload: { letter: string }) => Promise<{ ok: boolean; error?: string }>;
  };
  /** DarkHub packages (modules/presets): inspect (dry run), install, uninstall, export this PC. */
  ext: {
    doc: (payload: { id: string; contribution: string; kind?: 'pages' | 'widgets'; lang?: string }) => Promise<{ ok: boolean; error?: string; html?: string; title?: string; version?: string }>;
    call: (payload: { id: string; method: string; params?: unknown }) => Promise<{ ok: boolean; value?: unknown; error?: string }>;
    log: (payload: { id: string; level: string; args: string[] }) => Promise<{ ok: boolean }>;
    logs: (payload: { id: string }) => Promise<{ ok: boolean; items: { at: string; level: string; text: string }[] }>;
    devList: () => Promise<{ ok: boolean; folders: string[] }>;
    devAdd: () => Promise<{ ok: boolean; error?: string; canceled?: boolean; id?: string; folder?: string; errors?: HubError[] }>;
    devRemove: (payload: { folder: string }) => Promise<{ ok: boolean }>;
  };
  hub: {
    list: () => Promise<{ ok: boolean; error?: string; packages?: HubInstalled[] }>;
    hardware: (payload?: { force?: boolean }) => Promise<{ ok: boolean; error?: string; hardware?: HubHardware }>;
    builtins: () => Promise<{ ok: boolean; builtins?: { id: string; title: string; risk: string; securityRelated: boolean }[] }>;
    inspect: (payload: { text: string; lang?: string }) => Promise<HubInspect>;
    install: (payload: { text: string }) => Promise<HubInstallResult>;
    uninstall: (payload: { id: string }) => Promise<{ ok: boolean; error?: string }>;
    exportMine: (payload: { name: string; github: string }) => Promise<{ ok: boolean; error?: string; text?: string; count?: number }>;
    openFile: () => Promise<{ ok: boolean; error?: string; canceled?: boolean; text?: string; file?: string }>;
    saveFile: (payload: { text: string; name: string }) => Promise<{ ok: boolean; error?: string; canceled?: boolean; file?: string }>;
    pendingLink: (payload?: { peek?: boolean }) => Promise<{ ok: boolean; link: { id: string } | null }>;
    onEvent: (cb: (m: HubEvent) => void) => () => void;
    catalog: {
      server: () => Promise<{ ok: boolean; server: HubServer }>;
      setServer: (payload: { url: string }) => Promise<{ ok: boolean; error?: string; server?: HubServer }>;
      search: (payload: { q?: string; type?: string; tier?: string; tag?: string; sort?: string; offset?: number; limit?: number }) => Promise<{ ok: boolean; error?: string; server?: HubServer; total?: number; items?: HubCatalogItem[] }>;
      detail: (payload: { id: string }) => Promise<{ ok: boolean; error?: string; server?: HubServer; pkg?: HubCatalogDetail }>;
      inspect: (payload: { id: string; version?: string; lang?: string }) => Promise<HubInspect & { remote?: { hub: string; tier: string; version: string; sha256: string } }>;
      install: (payload: { id: string; version?: string }) => Promise<HubInstallResult>;
      updates: () => Promise<{ ok: boolean; error?: string; items?: { id: string; installed: string; latest: string; name: HubText }[] }>;
      update: (payload: { id: string }) => Promise<HubInstallResult & { updatedFrom?: string }>;
    };
    mcp: {
      status: () => Promise<HubMcpStatus>;
      setEnabled: (payload: { on: boolean }) => Promise<HubMcpStatus>;
      regenerate: () => Promise<HubMcpStatus>;
      answer: (payload: { id: string; ok: boolean }) => Promise<{ ok: boolean }>;
    };
  };
  /** Kakugan (kakugan.darkhub.ink): Steam hours/cards farm panel. Session kept in the main process. */
  kakugan: {
    state: () => Promise<KgResult<{ status?: KgStatus; plans?: KgPlan[]; me?: KgMe | null }>>;
    login: (payload: { email: string; password: string }) => Promise<KgResult<{ me?: KgMe }>>;
    logout: () => Promise<KgResult<{}>>;
    dashboard: () => Promise<KgResult<{ dashboard?: KgDashboard }>>;
    steamLoginStart: (payload: { planId?: string; accountId?: string }) => Promise<KgResult<{ attempt?: KgLoginAttempt }>>;
    steamLoginPoll: (payload: { id: string }) => Promise<KgResult<{ attempt?: KgLoginAttempt }>>;
    steamLoginCode: (payload: { id: string; code: string }) => Promise<KgResult<{ attempt?: KgLoginAttempt }>>;
    steamLoginCancel: (payload: { id: string }) => Promise<KgResult<{}>>;
    updateAccount: (payload: { id: string; patch: { games?: number[]; farmCards?: boolean; invisible?: boolean; paused?: boolean; customGame?: string | null } }) => Promise<KgResult<{}>>;
    accountInput: (payload: { id: string; kind: 'password' | 'email_code' | 'app_code'; value: string }) => Promise<KgResult<{}>>;
    removeAccount: (payload: { id: string }) => Promise<KgResult<{}>>;
    searchGames: (payload: { q: string }) => Promise<KgResult<{ games?: KgGame[] }>>;
    gameNames: (payload: { ids: number[] }) => Promise<KgResult<{ games?: KgGame[] }>>;
    openSite: (payload: { page: string }) => Promise<KgResult<{}>>;
    getSettings: () => Promise<KgResult<{ notify?: boolean; autoPause?: boolean }>>;
    setSettings: (payload: { notify?: boolean; autoPause?: boolean }) => Promise<KgResult<{ notify?: boolean; autoPause?: boolean }>>;
  };
  /** Restores Windows components removed by a custom ISO (Media Player, .NET 3.5, Store apps, Store, winget). */
  restore: {
    status: () => Promise<{ ok: boolean; error?: string; items?: RestoreComponent[]; winget?: boolean; elevated?: boolean; isoNote?: boolean }>;
    install: (payload: { id: string; isoRoot?: string }) => Promise<{ ok: boolean; error?: string; restartNeeded?: boolean }>;
  };
  /** In-game overlay (PresentMon frame timing + the app's sensors). */
  overlay: {
    status: () => Promise<OverlayStatus>;
    layouts: () => Promise<OvlLayoutsState>;
    saveLayout: (payload: { layout: OvlLayout }) => Promise<OvlLayoutsState>;
    newLayout: (payload: { preset: string }) => Promise<OvlLayoutsState>;
    deleteLayout: (payload: { id: string }) => Promise<OvlLayoutsState>;
    activateLayout: (payload: { id: string }) => Promise<OvlLayoutsState>;
    preview: (payload: { layout: OvlLayout }) => Promise<OvlPreview>;
    show: (payload?: { pid?: number }) => Promise<OverlayStatus>;
    hide: () => Promise<OverlayStatus>;
    setSettings: (payload: Partial<OverlaySettings> & { labels?: Record<string, string> }) => Promise<OverlayStatus & { hotkeyError?: string | null }>;
    power: () => Promise<OverlayPower>;
    resetEnergy: () => Promise<OverlayPower>;
    /** 80 PLUS catalog (downloaded on request, cached in userData). */
    psuCatalogStatus: () => Promise<{ ok: boolean; cached: boolean; fetchedAt: number | null; count: number; source: string }>;
    psuSearch: (payload: { query: string; refresh?: boolean; mains?: '115' | '230' | null }) => Promise<PsuSearchResult>;
    /** Two-point wall calibration: solve (and save when `save`) against the current PSU curve and hardware. */
    calibrate: (payload: { points: WallCalPoint[]; save?: boolean }) => Promise<WallCalResult>;
    clearCalibration: () => Promise<OverlayStatus>;
    processes: () => Promise<{ ok: boolean; processes: { pid: number; name: string; wsMb: number }[] }>;
    pickLogFolder: () => Promise<OverlayStatus & { canceled?: boolean }>;
    onEvent: (callback: (s: OverlayStatus) => void) => () => void;
  };
  /** Game save backup (save locations from the Ludusavi manifest / PCGamingWiki). */
  saves: {
    scan: (payload?: { refreshManifest?: boolean }) => Promise<SaveScan>;
    backup: (payload: { name: string; label?: string }) => Promise<{ ok: boolean; error?: string; skipped?: boolean; id?: string; files?: number; bytes?: number }>;
    backupAll: () => Promise<{ ok: boolean; results?: { name: string; ok: boolean; skipped?: boolean; error?: string }[] }>;
    versions: (payload: { name: string }) => Promise<{ ok: boolean; versions: SaveVersion[] }>;
    previewRestore: (payload: { name: string; id: string }) => Promise<{ ok: boolean; error?: string; targets?: { rel: string; dest: string | null; size: number; exists: boolean }[] }>;
    restore: (payload: { name: string; id: string }) => Promise<{ ok: boolean; error?: string; restored?: number; skipped?: string[]; registry?: number; safetyId?: string | null }>;
    removeVersion: (payload: { name: string; id: string }) => Promise<{ ok: boolean; error?: string }>;
    setSettings: (payload: Partial<SaveSettings>) => Promise<{ ok: boolean; error?: string; settings?: SaveSettings }>;
    pickFolder: () => Promise<{ ok: boolean; canceled?: boolean; path?: string }>;
    addCustom: (payload: { name?: string }) => Promise<SaveScan & { canceled?: boolean }>;
    removeCustom: (payload: { name: string }) => Promise<SaveScan>;
    openFolder: (payload: { name?: string }) => Promise<{ ok: boolean }>;
    onEvent: (callback: (e: { type: string; stage?: string; game?: string; id?: string }) => void) => () => void;
  };
  /** Scheduled maintenance (runs while DarkHub is open or in the tray; off by default). */
  maint: {
    state: () => Promise<MaintState>;
    setTask: (payload: { id: string; patch: Partial<Pick<MaintTask, 'enabled' | 'freq' | 'time' | 'weekday' | 'day'>> & { options?: Record<string, unknown> } }) => Promise<MaintState>;
    runNow: (payload: { id: string }) => Promise<{ ok: boolean; error?: string; entry?: MaintHistoryEntry }>;
    onEvent: (callback: (e: { type: 'started' | 'finished'; id: string } & Partial<MaintHistoryEntry>) => void) => () => void;
  };
  /** GPU benchmark and the Hub ranking. */
  gpubench: {
    status: () => Promise<{ ok: boolean; engine: boolean; running: boolean; linked: boolean; canStoreToken: boolean; hub: string; runs: GpuBenchRun[]; stress: GpuStressRun[] }>;
    stress: (payload: { minutes: number; load: string; tempLimit: number }) => Promise<{ ok: boolean; error?: string; run?: GpuStressRun }>;
    removeStress: (payload: { id: string }) => Promise<{ ok: boolean }>;
    ranking: (payload: { test: string }) => Promise<{ ok: boolean; test?: string; items?: GpuRankRow[]; error?: string }>;
    viewport: (payload: { x: number; y: number; w: number; h: number; visible?: boolean }) => Promise<{ ok: boolean }>;
    run: (payload: { ranked?: boolean; quick?: boolean; label?: string }) => Promise<{ ok: boolean; error?: string; run?: GpuBenchRun }>;
    cancel: () => Promise<{ ok: boolean }>;
    remove: (payload: { id: string }) => Promise<{ ok: boolean }>;
    link: () => Promise<{ ok: boolean; error?: string }>;
    unlink: () => Promise<{ ok: boolean }>;
    openRanking: (payload: { id?: string }) => Promise<{ ok: boolean }>;
    onEvent: (callback: (e: GpuBenchProgress | GpuStressEvent | { type: 'tick'; fps: number } | { type: 'link'; code: string }) => void) => () => void;
  };
  /** Before/after benchmark. */
  bench: {
    run: (payload: { label?: string; quick?: boolean; skipDisk?: boolean; diskDir?: string }) => Promise<{ ok: boolean; error?: string; run?: BenchRun }>;
    cancel: () => Promise<{ ok: boolean }>;
    history: () => Promise<{ ok: boolean; runs?: BenchRun[] }>;
    compare: (payload: { a: string; b: string }) => Promise<{
      ok: boolean; error?: string; warnings?: string[];
      rows?: { metric: string; unit: string; before: number; after: number; change: number; threshold: number; verdict: 'better' | 'worse' | 'same' }[];
    }>;
    remove: (payload: { id: string }) => Promise<{ ok: boolean }>;
    onEvent: (callback: (e: { type: 'progress'; test: string; run: number; runs: number }) => void) => () => void;
  };
  /** Startup manager: Run keys, Startup folders, logon/boot tasks, auto services; toggled like Task Manager. */
  startup: {
    list: () => Promise<{
      ok: boolean; error?: string; items?: StartupItem[]; eventsReadable?: boolean; elevated?: boolean;
      boots?: { at: number; totalMs: number | null; mainPathMs: number | null; postBootMs: number | null }[];
      history?: { at: number; id: string; name: string; kind: string; from: boolean; to: boolean }[];
    }>;
    setEnabled: (payload: { item: StartupItem; enabled: boolean }) => Promise<{ ok: boolean; error?: string }>;
    undo: (payload: { index: number }) => Promise<{ ok: boolean; error?: string }>;
  };
  /** Text Editor code runner: toolchains found on the PC (JavaScript/PowerShell/Batch always). */
  code: {
    runtimes: (payload?: { refresh?: boolean }) => Promise<{ ok: boolean; error?: string; runtimes?: Record<string, { label: string; available: boolean; path: string | null }> }>;
    run: (payload: { language: string; code: string; input?: string; timeoutSec?: number }) => Promise<{
      ok: boolean; error?: string; runtime?: string; phase?: 'compile' | 'run';
      code?: number; stdout?: string; stderr?: string; ms?: number; timedOut?: boolean; cancelled?: boolean;
    }>;
    cancel: () => Promise<{ ok: boolean }>;
  };
  vault: {
    /** autoLockSaved: false until the auto-lock choice is stored by the main process (older versions kept it in localStorage). */
    status: () => Promise<{ initialized: boolean; locked: boolean; autoLockMinutes: number; autoLockSaved?: boolean; unlockedVia?: 'master' | 'recovery' | null }>;
    setAutoLockMinutes: (minutes: number) => Promise<{ ok: boolean; error?: string }>;
    init: (payload: { masterPassword: string }) => Promise<any>;
    unlock: (payload: { masterPassword: string }) => Promise<any>;
    unlockWithRecoveryWords: (payload: { words: string }) => Promise<any>;
    lock: () => Promise<{ ok: boolean }>;
    /** The vault was locked in the main process; reason 'idle' = auto-lock. */
    onLocked: (callback: (info?: { reason?: 'idle' | 'user' }) => void) => () => void;
    list: () => Promise<any>;
    add: (payload: { site: string; username: string; password: string; notes?: string }) => Promise<any>;
    update: (payload: { id: string; site?: string; username?: string; password?: string; notes?: string }) => Promise<any>;
    remove: (payload: { id: string }) => Promise<any>;
    reveal: (payload: { id: string }) => Promise<any>;
    copyPassword: (payload: { id: string }) => Promise<any>;
    /** currentMasterPassword may be omitted only when the vault was unlocked with the recovery words. Returns new recoveryWords. */
    changeMasterPassword: (payload: { currentMasterPassword?: string; newMasterPassword: string }) => Promise<any>;
    regenerateRecoveryWords: () => Promise<any>;
    export: (payload: { targetPath: string }) => Promise<any>;
    import: (payload: { sourcePath: string }) => Promise<any>;
    /** Seals the encrypted vault with a one-time key and uploads it to Susuya for 1 h; the code carries the key. */
    transferSend: () => Promise<{ ok: boolean; error?: string; code?: string; expiresAt?: number }>;
    transferCancel: () => Promise<{ ok: boolean; error?: string }>;
    transferReceive: (payload: { code: string }) => Promise<{ ok: boolean; error?: string }>;
    bridgeStatus: () => Promise<VaultBridgeStatus | { ok: false; error: string }>;
    registerBrowserHost: (browser: VaultBridgeBrowser) => Promise<VaultBridgeStatus | { ok: false; error: string }>;
    unregisterBrowserHost: (browser: VaultBridgeBrowser) => Promise<VaultBridgeStatus | { ok: false; error: string }>;
    revokeBrowserClient: (clientId: string) => Promise<VaultBridgeStatus | { ok: false; error: string }>;
    openExtensionFolder: () => Promise<{ ok: boolean; path?: string; error?: string }>;
    setBridgeLanguage: (lang: string) => Promise<{ ok: boolean }>;
    onBridgeChanged: (callback: () => void) => () => void;
  };
  security: {
    scanProcesses: () => Promise<{ ok: boolean; error?: string; processes: any[] }>;
    killProcess: (pid: number) => Promise<any>;
    auditTracking: () => Promise<any>;
    blockTracking: () => Promise<any>;
    unblockTracking: () => Promise<any>;
    getSecurityScore: () => Promise<any>;
    getTrackingDomains: () => Promise<any>;
    setCustomTrackingDomains: (payload: any) => Promise<any>;
    scanUrl: (payload: { url: string }) => Promise<any>;
    enablePhishingShield: () => Promise<any>;
    disablePhishingShield: () => Promise<any>;
    getPhishingShieldStatus: () => Promise<any>;
    getLiveNetworkConnections: () => Promise<any>;
    getCommunityRules: () => Promise<any>;
    importCommunityRules: (payload: any) => Promise<any>;
    resetCommunityRules: () => Promise<any>;
    advStatus: () => Promise<any>;
    advSetFeedEnabled: (payload: { id: string; enabled: boolean }) => Promise<any>;
    advUpdateFeeds: (payload?: { ids?: string[] }) => Promise<any>;
    advApplyHosts: () => Promise<any>;
    advRestoreHosts: () => Promise<any>;
    advApplyFirewall: () => Promise<any>;
    advRestoreFirewall: () => Promise<any>;
    advApplyHashes: () => Promise<any>;
    advRestoreHashes: () => Promise<any>;
    advHardeningStatus: () => Promise<any>;
    advHardeningApply: (payload: { id: string; mode?: 'audit' | 'block' }) => Promise<any>;
    advHardeningRestore: (payload: { id: string }) => Promise<any>;
  };
  fs: {
    readFile: (path: string) => Promise<any>;
    writeFile: (payload: any) => Promise<any>;
  };
  autoclicker: {
    status: () => Promise<any>;
    start: (payload: any) => Promise<any>;
    stop: () => Promise<any>;
    toggle: (payload?: any) => Promise<any>;
    getHotkey: () => Promise<any>;
    setHotkey: (payload: any) => Promise<any>;
    setTabActive: (active: boolean) => Promise<any>;
    macroSetConfig: (payload: { speed?: number; loops?: number; continuous?: boolean; recordHotkey?: string; playHotkey?: string }) => Promise<any>;
    macroRecordStart: () => Promise<any>;
    macroRecordStop: () => Promise<any>;
    macroPlayStart: (payload?: { speed?: number; loops?: number; continuous?: boolean }) => Promise<any>;
    macroPlayStop: () => Promise<any>;
    macroClear: () => Promise<any>;
    macroOpenFile: () => Promise<any>;
    macroSaveFile: () => Promise<any>;
    macroCompileExe: () => Promise<any>;
    waypointsSave: (payload: { waypoints?: any[]; options?: { humanArc?: boolean }; compileToMacro?: boolean }) => Promise<any>;
    waypointsPlay: (payload?: { waypoints?: any[]; options?: { humanArc?: boolean }; speed?: number; loops?: number; continuous?: boolean }) => Promise<any>;
    waypointsPickScreen: (payload?: { replace?: boolean }) => Promise<any>;
    onChanged: (callback: (payload: { running: boolean; state: any; macro?: any }) => void) => () => void;
  };
  latency: {
    queryTimer: () => Promise<any>;
    getCpuTopology: () => Promise<any>;
    getConfig: () => Promise<any>;
    setConfig: (payload: any) => Promise<any>;
    enableUltra: () => Promise<any>;
    enableUltraStable: (payload: any) => Promise<any>;
    disableUltra: () => Promise<any>;
    toggleUltra: () => Promise<any>;
    boostNow: () => Promise<any>;
    launchGameWithProfile: (payload: any) => Promise<any>;
  };
  library: {
    fetchCover: (payload: { gameName: string; gameId?: string; forceRefresh?: boolean }) => Promise<any>;
    list: () => Promise<any>;
    upsert: (payload: any) => Promise<any>;
    upsertBulk: (payload: any) => Promise<any>;
    remove: (payload: any) => Promise<any>;
    discover: () => Promise<any>;
    onUpdated: (callback: (data: any) => void) => () => void;
    onGameStarted: (callback: (data: any) => void) => () => void;
    onGameStopped: (callback: (data: any) => void) => () => void;
    onActivityLogged: (callback: (data: any) => void) => () => void;
  };
  setup: {
    /** Lists of ids; ok only when nothing failed. `error` alone means the queue did not run. */
    installWinget: (apps: string[]) => Promise<{ ok: boolean; error?: string; installed?: string[]; already?: string[]; reboot?: string[]; failed?: string[] }>;
    detectHardware: () => Promise<any>;
    onInstallProgress: (callback: (log: any) => void) => () => void;
  };
  updater: {
    getStatus: () => Promise<any>;
    check: () => Promise<any>;
    download: () => Promise<any>;
    install: () => Promise<any>;
    onEvent: (callback: (payload: any) => void) => () => void;
  };
  darkpacer: {
    /** adapterLuid: DXGI adapter LUID as hex ('0' = any adapter) to pace only that GPU's swap chains. */
    start: (payload?: { targetFps?: number; pacingMode?: string; adapterLuid?: string }) => Promise<{ ok: boolean; isRunning: boolean; targetFps?: number; pacingMode?: string }>;
    stop: () => Promise<{ ok: boolean; isRunning: boolean }>;
    updateConfig: (payload: { targetFps?: number; pacingMode?: string; adapterLuid?: string }) => Promise<{ ok: boolean; targetFps?: number; pacingMode?: string }>;
    getMetrics: () => Promise<{
      isRunning: boolean;
      targetFps: number;
      pacingMode: string;
      targetFrametimeMs: number;
      currentFps: number;
      avgFps: number;
      low1Percent: number;
      low01Percent: number;
      currentFrametimeMs: number;
      frametimeJitterMs: number;
      stutterCount: number;
      activeGame?: string | null;
      history: number[];
    }>;
    createOverlay: () => Promise<{ ok: boolean }>;
    closeOverlay: () => Promise<{ ok: boolean }>;
    toggleOverlay: () => Promise<{ ok: boolean; isVisible: boolean }>;
    setOverlayClickThrough: (enabled: boolean) => Promise<{ ok: boolean; clickThrough: boolean }>;
    setOverlayConfig: (config: any) => Promise<{ ok: boolean; overlayConfig: any }>;
    getOverlayStatus: () => Promise<{ isOpen: boolean; clickThrough: boolean; config: any }>;
    /** Experimental Vulkan low-latency layer (Reflex / Anti-Lag 2 for AMD and Intel, Vulkan games only). */
    lowLatencyStatus: () => Promise<LowLatencyLayerStatus>;
    lowLatencyApply: (mode: LowLatencyMode) => Promise<{ ok: boolean; mode?: LowLatencyMode; restartRequired?: boolean; filesLeft?: boolean; error?: string }>;
    onMetrics: (callback: (metrics: any) => void) => () => void;
  };
  framepacer: {
    start: (payload?: { targetFps?: number; pacingMode?: string }) => Promise<{ ok: boolean; isRunning: boolean; targetFps?: number; pacingMode?: string; error?: string | null }>;
    stop: () => Promise<{ ok: boolean; isRunning: boolean }>;
    updateConfig: (payload: { targetFps?: number; pacingMode?: string }) => Promise<{ ok: boolean; targetFps?: number; pacingMode?: string }>;
    getMetrics: () => Promise<{
      isRunning: boolean;
      targetFps: number;
      pacingMode: string;
      targetFrametimeMs: number;
      currentFps: number;
      avgFps: number;
      low1Percent: number;
      low01Percent: number;
      currentFrametimeMs: number;
      frametimeJitterMs: number;
      stutterCount: number;
      activeGame?: string | null;
      injectStatus?: string;
      error?: string | null;
      history: number[];
    }>;
    createOverlay: () => Promise<{ ok: boolean }>;
    closeOverlay: () => Promise<{ ok: boolean }>;
    toggleOverlay: () => Promise<{ ok: boolean; isVisible: boolean }>;
    setOverlayClickThrough: (enabled: boolean) => Promise<{ ok: boolean; clickThrough: boolean }>;
    setOverlayConfig: (config: any) => Promise<{ ok: boolean; overlayConfig: any }>;
    getOverlayStatus: () => Promise<{ isOpen: boolean; clickThrough: boolean; config: any }>;
    /** Experimental Vulkan low-latency layer (Reflex / Anti-Lag 2 for AMD and Intel, Vulkan games only). */
    lowLatencyStatus: () => Promise<LowLatencyLayerStatus>;
    lowLatencyApply: (mode: LowLatencyMode) => Promise<{ ok: boolean; mode?: LowLatencyMode; restartRequired?: boolean; filesLeft?: boolean; error?: string }>;
    onMetrics: (callback: (metrics: any) => void) => () => void;
  };
  optiscaler: {
    analyze: (payload: any) => Promise<any>;
    apply: (payload: any) => Promise<any>;
    listBackups: (payload: any) => Promise<any>;
    restoreBackup: (payload: any) => Promise<any>;
    deleteBackup: (payload: any) => Promise<any>;
    createManualBackup: (payload: any) => Promise<any>;
    checkUpdate: () => Promise<any>;
    downloadUpdate: (payload: string | { url: string; version?: string }) => Promise<any>;
  };
  upscale: {
    dlssLatest: () => Promise<{ ok: boolean; error?: string; tag?: string; version?: string }>;
    inspectGame: (dir: string) => Promise<DlssGameInfo & { ok: boolean; error?: string; dir?: string }>;
    updateGame: (dir: string, force?: boolean) => Promise<DlssGameInfo & { ok: boolean; error?: string; updated?: { file: string; from: string | null; to: string }[] }>;
    restoreGame: (dir: string) => Promise<{ ok: boolean; error?: string; restored?: string[] }>;
    scanLibrary: () => Promise<{ ok: boolean; error?: string; latest?: string; games?: (DlssGameInfo & { name: string; dir: string; appId?: string })[] }>;
    autopilotStatus: () => Promise<{ ok: boolean; error?: string; installed: { tag: string; exe: string } | null; latest: string | null; updateAvailable?: boolean; notesUrl?: string }>;
    autopilotInstall: () => Promise<{ ok: boolean; error?: string; installed?: { tag: string; exe: string } | null }>;
    autopilotLaunch: () => Promise<{ ok: boolean; error?: string; tag?: string }>;
    onLog: (callback: (msg: { dir: string; line: string }) => void) => () => void;
  };
  dlss5: {
    detectGpu: () => Promise<{ ok: boolean; error?: string; vendor: 'nvidia' | 'amd' | 'intel' | 'other' | 'unknown'; model: string; driverVersion: string; isRtx: boolean; isAmd: boolean; isIntel: boolean; defaultProfile: 'nvidia' | 'amd' | null }>;
    scanGame: (payload: string | { path: string }) => Promise<{
      ok: boolean;
      gameName?: string;
      exePath?: string | null;
      targetDir?: string;
      searchBaseDir?: string;
      engine?: string;
      graphicsApi?: {
        primaryApi: string;
        apiName: string;
        apiBadge: string;
        hasD3D12: boolean;
        hasAgilitySdk: boolean;
        hasD3D11: boolean;
        hasVulkan: boolean;
        hasOpenGL: boolean;
        hasD3D9: boolean;
        isRemix?: boolean;
        is64?: boolean;
        bitness?: string;
        detectedApis: string[];
        importedDlls: string[];
        recommendedLoader: string;
        loaderReason: string;
        compatibilityNote: string;
      };
      dlssDetected?: boolean;
      existingDlls?: string[];
      installed?: boolean;
      installedProfile?: string | null;
      installedLoader?: string | null;
      manifest?: any;
      error?: string;
    }>;
    revert: (payload: string | { gamePath?: string; targetDir?: string }) => Promise<{ ok: boolean; msg?: string; error?: string; restoredCount?: number }>;
    getSteamGames: () => Promise<Array<{
      appId: string;
      name: string;
      installDir: string;
      headerUrl: string;
      isApplied: boolean;
    }>>;
    getRecentGames: () => Promise<Array<{ gameName: string; targetDir: string; exePath?: string | null; profile: string; loader: string; route?: string; neuralUpstream?: boolean; engine?: string; graphicsApi?: any; lastAppliedAt?: number }>>;
    openFolder: (targetPath: string) => Promise<{ ok: boolean; error?: string }>;
    onLog: (callback: (message: string) => void) => () => void;
  };
  metadata: {
    read: (path: string) => Promise<any>;
    remove: (payload: any) => Promise<any>;
    update: (payload: any) => Promise<any>;
  };
  metax: {
    read: (path: string) => Promise<import('./pages/metadata/metaxTypes').MetaxReadResult>;
    write: (payload: import('./pages/metadata/metaxTypes').MetaxWriteRequest) => Promise<import('./pages/metadata/metaxTypes').MetaxWriteResult>;
    setFileProps: (payload: { path: string; created?: number; modified?: number; accessed?: number; readOnly?: boolean; hidden?: boolean }) => Promise<{ ok: boolean; error?: string; fs?: import('./pages/metadata/metaxTypes').MetaxFsInfo }>;
    removeStream: (payload: { path: string; name: string }) => Promise<{ ok: boolean; error?: string; fs?: import('./pages/metadata/metaxTypes').MetaxFsInfo }>;
  };
  shell: {
    openExternal: (url: string) => Promise<{ ok: boolean; error?: string }>;
  };
  /** Dev-only IPC trace (electron/devBootstrap.js). Its channels are not registered when packaged. */
  dev?: {
    getTrace: () => Promise<DevTraceEntry[]>;
    clearTrace: () => Promise<{ ok: boolean }>;
    onIpcTrace: (callback: (entry: DevTraceEntry) => void) => () => void;
  };
  ssh: {
    getState: () => Promise<SshResult<SshVaultState>>;
    saveGroup: (g: { id?: string; name: string; parentId?: string | null; icon?: string; color?: string }) => Promise<SshResult<{ group: SshGroup }>>;
    deleteGroup: (id: string) => Promise<SshResult>;
    saveHost: (h: SshHostInput) => Promise<SshResult<{ host: SshHost }>>;
    deleteHost: (id: string) => Promise<SshResult>;
    /** dryRun (default true) only previews what ~/.ssh/config would add. */
    importSshConfig: (p?: { dryRun?: boolean }) => Promise<SshResult<{ imported: Array<SshHost | { alias: string; hostname: string; port: number; username: string; proxyJump: string | null }>; skipped: number; file: string }>>;
    saveCredential: (c: SshCredentialInput) => Promise<SshResult<{ credential: SshCredentialSummary }>>;
    generateKey: (p: { label: string; algorithm: 'ed25519' | 'rsa-4096'; passphrase?: string; username?: string }) => Promise<SshResult<{ credential: SshCredentialSummary; publicKey: string }>>;
    deleteCredential: (id: string) => Promise<SshResult>;
    /** { requestId } answers a pending handshake prompt; the full key fields add an entry by hand. */
    trustHostKey: (p: { requestId: string } | { hostname: string; port: number; keyType: string; fingerprintSha256: string; publicKeyB64: string }) => Promise<SshResult<{ knownHost: SshKnownHost | null }>>;
    rejectHostKey: (requestId: string) => Promise<SshResult<{ resolved: boolean }>>;
    deleteKnownHost: (id: string) => Promise<SshResult>;
    connect: (p: { sessionId: string; hostId: string; cols: number; rows: number; password?: string }) => Promise<SshResult<{ sessionId: string; status: string }>>;
    write: (sessionIds: string[], data: string) => Promise<SshResult<{ writtenCount: number }>>;
    resize: (sessionId: string, cols: number, rows: number) => Promise<SshResult<{ resized: boolean }>>;
    disconnect: (sessionId: string) => Promise<SshResult<{ closed: boolean }>>;
    /** root=true runs the server's sftp-server through sudo (sudoPassword defaults to the login password). */
    sftpOpen: (p: { sftpId: string; hostId: string; password?: string; root?: boolean; sudoPassword?: string }) => Promise<SshResult<{ remoteCwd: string; localCwd: string; root: boolean }>>;
    sftpListLocal: (dirPath: string) => Promise<SshResult<SshDirListing>>;
    sftpListRemote: (sftpId: string, remotePath: string) => Promise<SshResult<SshDirListing>>;
    sftpTransfer: (p: { transferId: string; sftpId: string; direction: 'upload' | 'download'; localPath: string; remotePath: string; overwrite?: boolean; conflict?: 'fail' | 'overwrite' | 'skip' }) => Promise<SshResult<{ transferId: string; filesDone: number; filesSkipped: number; totalBytes: number; unsafeNames?: string[] }>>;
    sftpCancelTransfer: (transferId: string) => Promise<SshResult<{ cancelled: boolean }>>;
    sftpFsOp: (p: { sftpId: string; side: 'local' | 'remote'; op: 'mkdir' | 'rename' | 'delete' | 'chmod' | 'touch' | 'symlink' | 'copy'; path: string; targetPath?: string; mode?: string }) => Promise<SshResult>;
    sftpReadText: (p: { sftpId: string; side: 'local' | 'remote'; path: string; force?: boolean }) => Promise<SshResult<SshTextFile>>;
    sftpWriteText: (p: { sftpId: string; side: 'local' | 'remote'; path: string; content: string; encoding?: string; eol?: 'lf' | 'crlf'; bom?: boolean; expectedMtimeMs?: number; expectedSize?: number; force?: boolean; create?: boolean }) => Promise<SshResult<{ path: string; size: number; mtimeMs: number }>>;
    sftpStat: (p: { sftpId: string; side: 'local' | 'remote'; path: string }) => Promise<SshResult<SshFileStat>>;
    sftpDu: (p: { sftpId: string; side: 'local' | 'remote'; path: string }) => Promise<SshResult<{ files: number; dirs: number; bytes: number }>>;
    sftpEditExternal: (p: { sftpId: string; path: string }) => Promise<SshResult<{ watchId: string; localPath: string }>>;
    sftpStopWatch: (watchId: string) => Promise<SshResult<{ stopped: boolean }>>;
    setLogging: (sessionId: string, on: boolean) => Promise<SshResult<{ logging: boolean; logFile: string | null }>>;
    respondAuth: (requestId: string, answers: string[] | null) => Promise<SshResult<{ resolved: boolean }>>;
    serialPorts: () => Promise<SshResult<{ ports: { port: string; name: string }[] }>>;
    serialConnect: (p: SshSerialOptions & { sessionId: string }) => Promise<SshResult<{ sessionId: string; status: string }>>;
    serialBreak: (sessionId: string) => Promise<SshResult<{ sent: boolean }>>;
    saveSettings: (p: { terminal: Partial<SshTerminalSettings> }) => Promise<SshResult<{ settings: { terminal: SshTerminalSettings } }>>;
    openLog: (id: string) => Promise<SshResult>;
    openLogsFolder: () => Promise<SshResult>;
    pathsOf: (files: FileList | File[]) => string[];
    sftpClose: (sftpId: string) => Promise<SshResult<{ closed: boolean }>>;
    saveSnippet: (p: { kind?: 'snippet'; id?: string; name: string; body: string; packageId?: string | null; argsSchema?: Partial<SshSnippetArg>[]; tags?: string[]; runOnConnect?: boolean } | { kind: 'package'; id?: string; name: string; description?: string; icon?: string }) => Promise<SshResult<{ snippet?: SshSnippet; package?: SshSnippetPackage }>>;
    deleteSnippet: (id: string, kind?: 'snippet' | 'package') => Promise<SshResult>;
    runSnippet: (p: { snippetId: string; sessionIds: string[]; args?: Record<string, string> }) => Promise<SshResult<{ sentTo: string[] }>>;
    saveTunnel: (t: { id?: string; hostId: string; label?: string; kind: SshTunnelKind; bindAddress?: string; bindPort: number; targetHost?: string | null; targetPort?: number | null; autoStart?: boolean }) => Promise<SshResult<{ tunnel: SshTunnel }>>;
    deleteTunnel: (id: string) => Promise<SshResult>;
    startTunnel: (id: string) => Promise<SshResult<{ status: string; boundPort: number | null }>>;
    stopTunnel: (id: string) => Promise<SshResult<{ status: string }>>;
    on: <K extends keyof SshEventMap>(channel: K, callback: (e: SshEventMap[K]) => void) => () => void;
  };
  share: {
    state: () => Promise<ShareState>;
    setConfig: (patch: Partial<ShareConfig>) => Promise<ShareState>;
    pickAndUpload: () => Promise<{ ok: boolean; error?: string; results?: ShareUploadResult[] }>;
    uploadFiles: (files: FileList | File[]) => Promise<{ ok: boolean; error?: string; results?: ShareUploadResult[] }>;
    uploadScreenshot: (file: string) => Promise<ShareUploadResult>;
    cancel: (jobId: string) => Promise<{ ok: boolean }>;
    remove: (id: string) => Promise<ShareState>;
    copy: (text: string) => Promise<{ ok: boolean; error?: string }>;
    qr: (text: string) => Promise<{ ok: boolean; error?: string; dataUrl?: string }>;
    capture: () => Promise<ShareShotResult>;
    /** Snipping-Tool style: freezes the screen, the user drags a rectangle (Esc cancels → cancelled: true). */
    captureRegion: () => Promise<ShareShotResult>;
    /** Region selection returned as a PNG data URL, nothing saved or uploaded (used by OCR). */
    grabRegion: () => Promise<{ ok: boolean; error?: string; cancelled?: boolean; dataUrl?: string; width?: number; height?: number }>;
    openFolder: () => Promise<{ ok: boolean; error?: string }>;
    recentShots: () => Promise<{ ok: boolean; error?: string; files?: { file: string; name: string; bytes: number; at: number }[] }>;
    displays: () => Promise<{ ok: boolean; error?: string; displays?: ShareDisplay[] }>;
    aiStatus: () => Promise<{ ok: boolean; available: boolean }>;
    enhance: (file: string) => Promise<{ ok: boolean; error?: string; file?: string; width?: number; height?: number; ms?: number }>;
    onEvent: (callback: (e: ShareEvent) => void) => () => void;
  };
  realtime: {
    status: () => Promise<RealtimeStatus>;
    setConfig: (patch: { optimizer?: Partial<RealtimeConfig['optimizer']>; protection?: Partial<RealtimeConfig['protection']> }) => Promise<RealtimeStatus>;
    quarantineList: () => Promise<{ ok: boolean; error?: string; items?: QuarantineItem[] }>;
    quarantineRestore: (id: string) => Promise<{ ok: boolean; error?: string; restoredTo?: string }>;
    quarantineDelete: (id: string) => Promise<{ ok: boolean; error?: string }>;
    clamavInstall: () => Promise<{ ok: boolean; error?: string; status?: ClamAvStatus }>;
    clamavUpdate: () => Promise<{ ok: boolean; error?: string; stale?: boolean; status?: ClamAvStatus }>;
    scanFiles: () => Promise<{ ok: boolean; error?: string; queued?: number; canceled?: boolean }>;
    onEvent: (callback: (e: RealtimeEvent) => void) => () => void;
  };
  hwsensors: {
    status: () => Promise<HwSensorsStatus>;
    setEnabled: (payload: { enabled: boolean }) => Promise<HwSensorsStatus & { reboot?: boolean }>;
  };
  /** Sensor history (last hour), temperature alerts and recording to CSV. */
  sensors: {
    history: (payload: { minutes: 5 | 15 | 60 }) => Promise<SensorHistoryData>;
    status: () => Promise<SensorRecorderStatus>;
    setAlerts: (payload: { alerts: SensorAlerts; lang: string }) => Promise<SensorRecorderStatus>;
    record: (payload: { on: boolean; lang?: string }) => Promise<SensorRecorderStatus>;
    showRecording: () => Promise<{ ok: boolean }>;
    resetMinMax: () => Promise<{ ok: boolean }>;
  };
  diskscan: {
    drives: () => Promise<{ ok: boolean; error?: string; drives?: DiskMapDrive[] }>;
    pickFolder: () => Promise<{ ok: boolean; canceled?: boolean; path?: string }>;
    start: (payload: { root: string }) => Promise<{ ok: boolean; error?: string; root?: string }>;
    cancel: () => Promise<{ ok: boolean }>;
    status: () => Promise<DiskMapStatus>;
    view: (payload: { id?: string; minFraction?: number; maxNodes?: number; filter?: string; showFree?: boolean }) => Promise<{
      ok: boolean; error?: string; tree?: DiskMapNode; volume?: { total: number; free: number } | null; trail?: { id: string; name: string }[]; total?: number; filterErrors?: string[]; status?: DiskMapStatus;
    }>;
    info: (payload: { id: string; filter?: string }) => Promise<{ ok: boolean; error?: string; info?: DiskMapInfo }>;
    tag: (payload: { id: string; color: DiskMapTag | null }) => Promise<{ ok: boolean; error?: string }>;
    open: (payload: { id: string }) => Promise<{ ok: boolean; error?: string }>;
    reveal: (payload: { id: string }) => Promise<{ ok: boolean; error?: string }>;
    trash: (payload: { id: string }) => Promise<{ ok: boolean; error?: string; path?: string; partial?: boolean; noRecycle?: 'noBin' | 'disabled' | 'tooBig' | 'unknown' | 'inBin' }>;
    deletePermanent: (payload: { id: string; confirmName: string }) => Promise<{ ok: boolean; error?: string; path?: string; partial?: boolean }>;
    /** For items inside a Recycle Bin: original path from the $I record, or orphan when that record is gone. */
    recycleInfo: (payload: { id: string }) => Promise<{ ok: boolean; inBin: boolean; original: string | null; orphan: boolean }>;
    exportReport: (payload: { id?: string; format: 'txt' | 'csv'; filter?: string }) => Promise<{ ok: boolean; canceled?: boolean; error?: string; path?: string; rows?: number }>;
    onProgress: (callback: (status: DiskMapStatus) => void) => () => void;
  };
  cleaner: {
    status: () => Promise<{ ok: boolean; engine: boolean; busy: string | null; backupDir: string | null; winapp2: CleanerDefinitions; url: string }>;
    updateDefinitions: () => Promise<CleanerResult<Omit<CleanerDefinitions, 'installed'>>>;
    removeDefinitions: () => Promise<{ ok: boolean; error?: string }>;
    listTargets: () => Promise<CleanerResult<{ targets: CleanerTarget[]; stats: { builtin: number; winapp2_sections: number; winapp2_detected: number; rejected_rules: number } }>>;
    scan: (payload: { ids: string[] }) => Promise<CleanerResult<CleanerRunResult>>;
    clean: (payload: { ids: string[]; apply?: boolean; confirm?: boolean; shred?: number }) => Promise<CleanerResult<CleanerRunResult>>;
    browsers: (payload: { browsers?: string[]; apply?: boolean; confirm?: boolean }) => Promise<CleanerResult<CleanerVacuumResult>>;
    regScan: () => Promise<CleanerResult<{ findings: CleanerFinding[] }>>;
    regClean: (payload: { ids: string[]; apply?: boolean; confirm?: boolean }) => Promise<CleanerResult<CleanerRegCleanResult>>;
    listBackups: () => Promise<CleanerResult<{ dir: string; backups: { name: string; bytes: number; modified: string }[] }>>;
    restoreBackup: (payload: { name: string }) => Promise<{ ok: boolean; error?: string; file?: string }>;
    openBackups: () => Promise<{ ok: boolean; error?: string }>;
  };
  recovery: {
    listDrives: () => Promise<RescueResult<{ drives: RescueDrive[]; system_disks: number[] }>>;
    inspectDisk: (payload: { target: string }) => Promise<RescueResult<RescueInspect>>;
    readSector: (payload: { target: string; lba: number; count?: number }) => Promise<RescueResult<RescueSector>>;
    writeSector: (payload: { target: string; lba: number; hex: string; apply?: boolean; confirmDisk?: number }) => Promise<RescueResult<RescuePlanResult>>;
    repairHeader: (payload: { target: string; mode: 'gpt' | 'mbr' | 'scan'; gptMode?: 'auto' | 'primary' | 'backup'; active?: boolean; apply?: boolean; confirmDisk?: number }) => Promise<RescueResult<RescuePlanResult & { volumes?: RescueVolumeHit[] }>>;
    setActive: (payload: { target: string; slot: number; apply?: boolean; confirmDisk?: number }) => Promise<RescueResult<RescuePlanResult>>;
    backupTable: (payload: { target: string; out?: string }) => Promise<RescueResult<{ out: string; bytes: number }>>;
    restoreBackup: (payload: { target: string; from: string; apply?: boolean; confirmDisk?: number }) => Promise<RescueResult<RescuePlanResult>>;
    clone: (payload: { source: string; target: string; sourcePart?: number; targetPart?: number; createImage?: boolean; overwrite?: boolean; verify?: boolean; apply?: boolean; confirmDisk?: number }) => Promise<RescueResult<RescueCloneResult>>;
    verify: (payload: { source: string; target: string; sourcePart?: number; targetPart?: number }) => Promise<RescueResult<{ match: boolean; source_sha256: string; target_sha256: string; bytes: number; cancelled?: boolean }>>;
    surfaceTest: (payload: { target: string; part?: number }) => Promise<RescueResult<RescueSurface>>;
    smart: () => Promise<RescueResult<{ disks: RescueSmart[] }>>;
    startCarve: (payload: { target: string; out: string; types?: string[]; maxMb?: number; startLba?: number; endLba?: number }) => Promise<RescueResult<RescueCarveResult>>;
    cancelCarve: () => Promise<{ ok: boolean; running?: boolean }>;
    cancel: () => Promise<{ ok: boolean; running?: boolean }>;
    status: () => Promise<{ ok: boolean; running: boolean; kind: string | null; startedAt: number | null }>;
    partitionList: () => Promise<RescueResult<{ elevated: boolean; usedLetters: string[]; disks: PartitionDisk[] }>>;
    partitionLimits: (payload: { disk: number; partition: number }) => Promise<RescueResult<{ min: number; max: number }>>;
    partitionPlan: (payload: PartitionRequest) => Promise<RescueResult<PartitionPlan>>;
    partitionApply: (payload: { planId: string; confirmName: string; ack?: boolean }) => Promise<PartitionApplyResult>;
    pickFolder: () => Promise<{ ok: boolean; canceled?: boolean; path?: string }>;
    pickImage: (payload?: { save?: boolean; defaultName?: string }) => Promise<{ ok: boolean; canceled?: boolean; path?: string }>;
    onProgress: (callback: (ev: RescueEvent) => void) => () => void;
  };
  wintools: {
    listFeatures: () => Promise<{ ok: boolean; error?: string; features?: Record<string, 'enabled' | 'disabled' | 'pending' | 'unavailable'> }>;
    setFeature: (payload: { id: string; enable: boolean }) => Promise<{ ok: boolean; error?: string; state?: string; requiresReboot?: boolean }>;
    run: (payload: { action: string }) => Promise<{ ok: boolean; error?: string; msg?: string }>;
    openPanel: (payload: { id: string }) => Promise<{ ok: boolean; error?: string }>;
    /** Read-only Windows Update check: what stops it from downloading, most likely cause first. */
    diagnoseWu: () => Promise<{ ok: boolean; error?: string; findings?: { id: string; level: 'bad' | 'warn'; data: Record<string, string> }[] }>;
  };
  driver: {
    detect: () => Promise<{
      ok: boolean;
      error?: string;
      rebootPending?: boolean;
      adapters?: Array<{
        model: string;
        vendor: 'nvidia' | 'amd' | 'intel' | 'virtual' | 'other';
        driverVersion: string;
        driverDate: string;
        driverProvider: string;
        videoProcessor: string;
        pnpId: string;
        vramMb: number;
        status: string;
        problem: string;
        isDedicated: boolean;
        genericDriver?: boolean;
        noDriver?: boolean;
        deviceId?: string;
        boardPartner?: string | null;
        officialSources: { manual: string; autoDetect: string; app: string } | null;
      }>;
    }>;
    openOfficial: (payload: { vendor: string; kind?: 'manual' | 'autoDetect' | 'app' }) => Promise<{ ok: boolean; url?: string; vendor?: string; kind?: string; error?: string }>;
    cameraStatus: () => Promise<CameraState>;
    repairCamera: () => Promise<CameraState & { steps?: string[] }>;
    scanMissing: () => Promise<{ ok: boolean; error?: string; missing?: DriverDevice[]; gpus?: DriverDevice[]; wuBlockers?: string[] }>;
    findDrivers: (payload?: { allowUnlock?: boolean }) => Promise<DriverFindResult>;
    install: (payload: { ids: string[]; restorePoint?: boolean; allowUnlock?: boolean; clean?: boolean }) => Promise<{
      ok: boolean;
      error?: string;
      results?: DriverInstallEvent[];
      rebootRequired?: boolean;
      /** Windows Update drivers that failed and were fetched from the Microsoft Update Catalog instead. */
      catalogFallback?: { tried: number; ok: number };
      after?: { missing: DriverDevice[]; gpus: DriverDevice[] } | null;
    }>;
    onInstallEvent: (callback: (ev: DriverInstallEvent) => void) => () => void;
  };
  powershell: {
    getPolicies: () => Promise<{ ok: boolean; error?: string; scopes?: Array<{ scope: string; policy: string }>; effective?: { scope: string; policy: string } }>;
    listScripts: () => Promise<{ ok: boolean; error?: string; rootExists?: boolean; root?: string; scripts?: Array<{ name: string; path: string; sizeBytes: number; modified: string; signature: { status: string; trusted: boolean; signer: string } }> }>;
    getSignature: (payload: { path: string }) => Promise<{ ok: boolean; error?: string; signature?: { status: string; trusted: boolean; signer: string } }>;
    runScript: (payload: { path: string; confirmUnsigned?: boolean }) => Promise<{ ok: boolean; needsConfirmation?: boolean; code?: number; stdout?: string; stderr?: string; signature?: { status: string; trusted: boolean; signer: string }; error?: string }>;
    openElevatedTerminal: (payload?: { startingPath?: string; shell?: 'powershell' | 'pwsh'; loadProfile?: boolean }) => Promise<{ ok: boolean; error?: string }>;
    previewTool: (payload: { id: string; params?: Record<string, unknown> }) => Promise<{ ok: boolean; error?: string; errors?: Record<string, string>; preview?: string; admin?: boolean; mutating?: boolean; kind?: string }>;
    runTool: (payload: { id: string; params?: Record<string, unknown>; confirm?: boolean }) => Promise<PsToolResult>;
    pickFolder: (payload?: { defaultPath?: string }) => Promise<{ ok: boolean; canceled?: boolean; path?: string; error?: string }>;
    pickSavePath: (payload: { ext: string; defaultName?: string }) => Promise<{ ok: boolean; canceled?: boolean; path?: string; error?: string }>;
    exportResult: (payload: { rows?: Array<Record<string, unknown>>; text?: string; format: 'csv' | 'json' | 'txt'; defaultName?: string }) => Promise<{ ok: boolean; canceled?: boolean; path?: string; error?: string }>;
    revealFile: (payload: { path: string }) => Promise<{ ok: boolean; error?: string }>;
    openReport: (payload: { path: string }) => Promise<{ ok: boolean; error?: string }>;
    wifiKey: (payload: { name: string }) => Promise<{ ok: boolean; key?: string; error?: string }>;
    hostsRead: () => Promise<PsToolResult>;
    hostsBackup: (payload: { name: string }) => Promise<{ ok: boolean; content?: string; error?: string }>;
    hostsPreview: (payload: { content: string }) => Promise<{ ok: boolean; added?: string[]; removed?: string[]; error?: string }>;
    hostsWrite: (payload: { content: string; confirm?: boolean }) => Promise<{ ok: boolean; needsConfirmation?: boolean; error?: string }>;
    customStart: (payload: { script: string; elevated?: boolean; confirm?: boolean }) => Promise<{ ok: boolean; runId?: string; elevated?: boolean; needsConfirmation?: boolean; error?: string }>;
    customStop: () => Promise<{ ok: boolean; running?: boolean; error?: string }>;
    customStatus: () => Promise<{ ok: boolean; running?: boolean }>;
    onCustomEvent: (callback: (ev: { runId: string; type: 'stdout' | 'stderr' | 'exit'; text?: string; code?: number; stopped?: boolean }) => void) => () => void;
    snippetsList: () => Promise<{ ok: boolean; snippets?: PsSnippet[]; error?: string }>;
    snippetSave: (payload: { id?: string; name: string; script: string; elevated?: boolean }) => Promise<{ ok: boolean; snippet?: PsSnippet; snippets?: PsSnippet[]; error?: string }>;
    snippetDelete: (payload: { id: string }) => Promise<{ ok: boolean; snippets?: PsSnippet[]; error?: string }>;
  };
  window: {
    minimize: () => Promise<void>;
    maximize: () => Promise<void>;
    isMaximized: () => Promise<boolean>;
    close: () => Promise<void>;
  };
  network: {
    ping: (host: string) => Promise<any>;
    portScan: (payload: any) => Promise<any>;
    flushDns: () => Promise<any>;
    resetTcp: () => Promise<any>;
    dnsInfo: () => Promise<any>;
    tracert: (host: string) => Promise<any>;
    adapterInfo: () => Promise<any>;
    /** lost: adapters that had an address before and are left without one. */
    renewIp: () => Promise<{ ok: boolean; output: string; lost?: string[] }>;
    latencyPresets: () => Promise<{ ok: boolean; presets?: NetLatencyPreset[]; error?: string }>;
    probe: (payload: { host: string; mode?: 'icmp' | 'tcp' }) => Promise<{ ok: boolean; ms?: number | null; mode?: string; error?: string }>;
    traceHops: (payload: { host: string; maxHops?: number }) => Promise<{ ok: boolean; hops?: NetTraceHop[]; output?: string; error?: string }>;
    bufferbloat: (payload: { host?: string; seconds?: number }) => Promise<NetBufferbloatResult>;
    mtuDiscover: (payload: { host?: string }) => Promise<{ ok: boolean; host?: string; payload?: number | null; mtu?: number | null; probes?: number; error?: string }>;
    latencyState: () => Promise<NetLatencyState>;
    applyLatencyTweak: (payload: { id: NetLatencyTweakId; value?: string; exe?: string }) => Promise<{ ok: boolean; msg?: string; error?: string; changed?: number; verified?: boolean }>;
    restoreLatencyTweak: (payload: { id: NetLatencyTweakId }) => Promise<{ ok: boolean; msg?: string; error?: string }>;
  };
}

export type NetLatencyTweakId = 'interruptModeration' | 'flowControl' | 'powerSaving' | 'ecn' | 'qos';
export interface NetLatencyPreset { id: string; label: string; host: string; mode: 'icmp' | 'tcp'; group: 'dns' | 'game' | 'region' }
export interface NetTraceHop { hop: number; rtts: (number | null)[]; ip: string | null; best: number | null }
export interface NetLatencyStats { count: number; received: number; lossPct: number; min: number | null; max: number | null; avg: number | null; median: number | null; p95: number | null; jitter: number | null }
export interface NetBufferbloatResult { ok: boolean; error?: string; host?: string; idle?: NetLatencyStats; loaded?: NetLatencyStats; idleSamples?: number[]; loadedSamples?: number[]; downMbps?: number; added?: number | null; grade?: string }
export interface NetAdapterProp { value: string | null; display: string; valid: string[] }
export interface NetLatencyAdapter { name: string; description: string; linkSpeed: string; mtu: number | null; props: Record<string, NetAdapterProp>; power: string; tcpAckFrequency: number | null; tcpNoDelay: number | null }
export interface NetLatencyState {
  ok: boolean;
  error?: string;
  adapters?: NetLatencyAdapter[];
  tcp?: { ecn: string; autotuning: string; timestamps: string };
  offload?: { rss: string; rsc: string };
  mmcss?: { networkThrottlingIndex: number | null; systemResponsiveness: number | null };
  qos?: { name: string; app: string; dscp: number | null }[];
  saved?: Partial<Record<NetLatencyTweakId, boolean>>;
  elevated?: boolean;
}

declare module 'crypto-js';

declare global {
  interface Window {
    darkhub: DarkHubAPI;
  }
}

export interface DlssFile { file: string; name: string; kind: 'sr' | 'rr' | 'fg'; version: string | null; hasOriginal: boolean; x64: boolean; behind: boolean }
export interface DlssGameInfo { latest?: string; tag?: string; anticheat?: string | null; files?: DlssFile[] }
export type ShareShotResult = { ok: boolean; error?: string; file?: string; width?: number; height?: number; bytes?: number; ms?: number; scale?: number; entry?: ShareEntry; uploadError?: string; cancelled?: boolean };
export interface ShareConfig { hotkey: string; regionHotkey: string; folder: string; autoUpload: boolean; copyImage: boolean; clip: 'image' | 'link' | 'both' | 'none'; sound: boolean; ttl: number; monitor: string; regionMonitor: string; regionUpscale: 'off' | 'auto' | '2' | '3' | '4'; upscaleMethod: 'sharp' | 'smooth'; aiEnhance: 'off' | 'region' | 'all'; aiQuality: 'fast' | 'max'; aiStyle: 'photo' | 'anime' }
export interface ShareEntry { id: string; name: string; size: number; kind?: string; createdAt: number; expiresAt: number; pageUrl: string; directUrl: string; origin?: string }
export interface ShareUploadResult { ok: boolean; error?: string; entry?: ShareEntry }
export interface ShareDisplay { id: string; label: string; primary: boolean; width: number; height: number; x: number; y: number; scaleFactor: number }
export interface ShareState { ok: boolean; error?: string; config: ShareConfig; hotkeyActive: boolean; regionHotkeyActive: boolean; history: ShareEntry[]; uploading: number }
export type ShareEvent =
  | { type: 'start'; jobId: string; name: string; origin: string }
  | { type: 'progress'; jobId: string; sent: number; total: number }
  | { type: 'done'; jobId: string; entry: ShareEntry }
  | { type: 'error'; jobId: string; name: string; error: string }
  | { type: 'screenshot'; file: string; width: number; height: number; bytes: number; ms: number }
  | { type: 'enhance'; file: string; percent?: number; done?: boolean; out?: string; width?: number; height?: number; ms?: number; error?: string };
export interface RealtimeRule { name: string; action: 'lower' | 'close' }
export interface RealtimeConfig {
  optimizer: { enabled: boolean; smart: boolean; memory: boolean; memoryThresholdPct: number; minProcessMb: number; cooldownMin: number; rules: RealtimeRule[] };
  protection: { enabled: boolean; folders: string[]; clamav: boolean; autoQuarantine: boolean; maxFileMb: number; allowHashes: string[] };
}
export interface RealtimeEvent {
  source?: 'optimizer' | 'protection';
  at: number;
  level: 'info' | 'action' | 'error' | 'threat';
  event: string;
  [k: string]: unknown;
}
export interface ClamAvStatus { installed: boolean; database: boolean; databaseAgeMs: number | null }
export interface QuarantineItem { id: string; originalPath: string; at: number; sha256?: string; size?: number; engine?: string; detection?: string }
export interface RealtimeStatus {
  ok: boolean;
  error?: string;
  config: RealtimeConfig;
  optimizer: { running: boolean; stats: { trims: number; freedMb: number; lowered: number; closed: number; since: number }; memory: { availMb: number; totalMb: number }; nextTrimAt: number; log: RealtimeEvent[] };
  protection: { running: boolean; folders: number; queue: number; stats: { scanned: number; detections: number; quarantined: number; since: number }; log: RealtimeEvent[]; hashes: number; clamav: ClamAvStatus; defender: boolean | null };
  quarantine: number;
}

export type SensorMetricId = 'cpuTemp' | 'gpuTemp' | 'gpuHotspot' | 'diskTemp' | 'cpuLoad' | 'gpuLoad' | 'ramUsed' | 'diskActivity' | 'cpuClock' | 'gpuClock' | 'cpuPower' | 'gpuPower' | 'netDown' | 'netUp';
export interface SensorSeries { unit: string; data: ({ min: number; avg: number; max: number } | null)[]; last: number | null; stats: { min: number; avg: number; max: number } | null }
export interface SensorHistoryData { ok: boolean; error?: string; from: number; step: number; points: number; metrics: Record<SensorMetricId, SensorSeries> }
/** A null limit = that alert is off. */
export interface SensorAlerts { enabled: boolean; limits: { cpuTemp: number | null; gpuTemp: number | null; diskTemp: number | null } }
export interface SensorRecorderStatus { ok: boolean; canceled?: boolean; error?: string | null; alerts: SensorAlerts; recording: { file: string; rows: number; startedAt: number } | null; lastFile: string | null }
export interface HwSensorsStatus { ok: boolean; error?: string | null; enabled?: boolean; available?: boolean; running?: boolean; pawnio?: boolean; lastSample?: number }
export type DiskMapTag = 'red' | 'yellow' | 'green' | 'blue';
export interface DiskMapDrive { root: string; label: string; fs: string; total: number; free: number; type: 'local' | 'removable' | 'network' }
export interface DiskMapStatus {
  ok: boolean; active: boolean; root?: string; running?: boolean; error?: string | null;
  done?: { dirs: number; files: number; errors: number; ms: number } | null;
  dirs?: number; files?: number; bytes?: number; errors?: number; elapsedMs?: number; volume?: { total: number; free: number } | null;
}
export interface DiskMapNode {
  id: string; name: string; size: number; kind: 'dir' | 'file' | 'rest' | 'free' | 'unknown';
  files?: number; count?: number; cls?: string; tag?: DiskMapTag; children?: DiskMapNode[];
}
export interface DiskMapInfo {
  id: string; kind: 'dir' | 'file'; name: string; path: string; size: number; files?: number; dirs?: number; cls?: string;
  mtime: number | null; ctime: number | null; atime?: number | null; attr: number; tag: DiskMapTag | null; isRoot?: boolean; parent?: string;
}
export type VaultBridgeBrowser = 'chrome' | 'edge' | 'firefox';
export interface VaultBridgeBrowserStatus { browser: VaultBridgeBrowser; label: string; registered: boolean; foreignRegistration: boolean; manifestPath: string }
export interface VaultBridgeClient { id: string; name: string; browser: string; caller: string | null; createdAt: number; lastSeenAt: number | null; connected: boolean }
export interface VaultBridgeStatus {
  ok: true; supported: boolean; serverRunning: boolean; unlocked: boolean; hostName: string;
  extensionIds: { chromium: string; gecko: string }; extensionFolder: string | null;
  browsers: VaultBridgeBrowserStatus[]; clients: VaultBridgeClient[];
}
