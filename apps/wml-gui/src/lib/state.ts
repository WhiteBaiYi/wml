import { reactive } from 'vue'
import { listen } from '@tauri-apps/api/event'
import {
  api,
  extractErrorMessage,
  type AccountSummary,
  type BootstrapData,
  type Config,
  type CoreEvent,
  type DownloadFailureDetail,
  type GameLifecycleEvent,
  type Instance,
  type LaunchPreflightReport,
  type PathsInfo,
  type SkinProfileData,
} from './api'
import { resolveUiLang, tr, uiLang } from './i18n'
import defaultIrisesBg from '../assets/irises-bg.jpg'
import {
  applyPaletteToDocument,
  DEFAULT_IRISES_PALETTE,
  extractPaletteFromImage,
  extractPaletteFromSource,
  type ExtractedPalette,
  type UiStyleMode,
} from './palette'

export type NavTab = 'showcase' | 'home' | 'instances' | 'settings'
export type SettingsSubTab = 'appearance' | 'account' | 'game' | 'java' | 'feedback'
export type InstanceDetailTab = 'overview' | 'manage' | 'download' | 'logs'

export interface DownloadQueueItem {
  id: number
  key?: string
  kind: 'mod' | 'resourcepack' | 'shader' | 'instance' | 'java'
  title: string
  subtitle?: string
  instanceName?: string
  slug?: string
  status: 'queued' | 'downloading' | 'done' | 'failed' | 'cancelled'
  error?: string
}

export interface WorkerSlotState {
  slot: number
  label: string
  downloadedBytes: number
  totalBytes?: number
  speedBps: number
  attempt: number
  maxAttempts: number
  active: boolean
}

export interface DownloadState {
  visible: boolean
  expanded: boolean
  active: boolean
  stageText: string
  stageStep: number
  stageTotal: number
  batchId: number
  stageKind: string
  completedItems: number
  totalItems: number
  downloadedBytes: number
  totalBytes?: number
  speedBps: number
  etaSecs?: number
  failedItems: number
  retryingItems: number
  slots: WorkerSlotState[]
  lastSummary: string
  failures: DownloadFailureDetail[]
}

export interface LogEntryLine {
  id: number
  stream: 'stdout' | 'stderr'
  level: 'INFO' | 'WARN' | 'ERROR' | 'OTHER'
  line: string
  ts: string
}

export interface ToastNotice {
  id: number
  kind: 'info' | 'success' | 'warn' | 'error'
  text: string
}

export interface DeviceCodeState {
  active: boolean
  verificationUri: string
  userCode: string
}

let logSeq = 1
let toastSeq = 1
let queueSeq = 1
let hideTimer: ReturnType<typeof setTimeout> | null = null
let queuePumpRunning = false

interface QueueExecutor {
  run: () => Promise<void>
  onCancel?: () => void
}

const queueExecutors = new Map<number, QueueExecutor>()

function loadCachedSkinFromStorage(): SkinProfileData | null {
  try {
    const raw = localStorage.getItem('wml-avatar-cache')
    if (!raw) return null
    return JSON.parse(raw) as SkinProfileData
  } catch {
    return null
  }
}

function saveCachedSkinToStorage(data: SkinProfileData | null) {
  try {
    if (!data) localStorage.removeItem('wml-avatar-cache')
    else localStorage.setItem('wml-avatar-cache', JSON.stringify(data))
  } catch {
    // ignore storage quota errors
  }
}

export const appStore = reactive({
  ready: false,
  activeTab: 'home' as NavTab,
  settingsSubTab: 'appearance' as SettingsSubTab,
  instanceDetailTab: 'overview' as InstanceDetailTab,
  sidebarCollapsed: localStorage.getItem('wml-sidebar-collapsed') === '1',
  version: '0.5.2',
  os: '',
  arch: '',
  config: null as Config | null,
  paths: null as PathsInfo | null,
  selectedInstance: null as string | null,
  instances: [] as Instance[],
  selectedAccount: null as string | null,
  accounts: [] as AccountSummary[],
  skinProfile: loadCachedSkinFromStorage() as SkinProfileData | null,
  runningGame: { running: false, launching: false, instance: undefined as string | undefined },
  backgroundKind: 'default' as 'default' | 'image' | 'video',
  backgroundUrl: defaultIrisesBg as string,
  hasCustomBackground: false,
  glassMode: ((localStorage.getItem('wml-glass-mode') as UiStyleMode) || 'clear') as UiStyleMode,
  glassOpacity: Number(localStorage.getItem('wml-glass-opacity') ?? '0.16'),
  videoPaused: false,
  liveVideoPalette: localStorage.getItem('wml-live-video-palette') !== '0',
  reliefStrength: Number(localStorage.getItem('wml-relief') ?? '0.18'),
  palette: { ...DEFAULT_IRISES_PALETTE } as ExtractedPalette,
  deviceCode: { active: false, verificationUri: '', userCode: '' } as DeviceCodeState,
  droppedModpackPath: null as string | null,
  preflightReport: null as LaunchPreflightReport | null,
  selectedInstanceDetail: null as string | null,
  logs: [] as LogEntryLine[],
  toasts: [] as ToastNotice[],
  downloadQueue: [] as DownloadQueueItem[],
  download: {
    visible: false,
    expanded: false,
    active: false,
    stageText: '',
    stageStep: 0,
    stageTotal: 0,
    batchId: 0,
    stageKind: '',
    completedItems: 0,
    totalItems: 0,
    downloadedBytes: 0,
    totalBytes: undefined,
    speedBps: 0,
    etaSecs: undefined,
    failedItems: 0,
    retryingItems: 0,
    slots: [],
    lastSummary: '',
    failures: [],
  } as DownloadState,
})

export function pushToast(kind: ToastNotice['kind'], text: string) {
  const id = toastSeq++
  appStore.toasts.push({ id, kind, text })
  setTimeout(() => {
    const idx = appStore.toasts.findIndex((t) => t.id === id)
    if (idx >= 0) appStore.toasts.splice(idx, 1)
  }, kind === 'error' ? 6000 : 3500)
}

export function getQueueStatusByKey(key: string): DownloadQueueItem['status'] | null {
  for (let i = appStore.downloadQueue.length - 1; i >= 0; i--) {
    const item = appStore.downloadQueue[i]
    if (item.key === key && (item.status === 'queued' || item.status === 'downloading')) {
      return item.status
    }
  }
  return null
}

function hasPendingQueueTasks(): boolean {
  return appStore.downloadQueue.some((i) => i.status === 'queued' || i.status === 'downloading')
}

function scheduleQueueAutoHide() {
  if (hideTimer) {
    clearTimeout(hideTimer)
    hideTimer = null
  }
  if (hasPendingQueueTasks() || appStore.download.active || appStore.download.failures.length > 0) {
    return
  }
  if (appStore.downloadQueue.some((i) => i.status === 'failed')) {
    return
  }
  hideTimer = setTimeout(() => {
    if (
      !hasPendingQueueTasks() &&
      !appStore.download.active &&
      appStore.download.failures.length === 0 &&
      !appStore.downloadQueue.some((i) => i.status === 'failed')
    ) {
      appStore.download.visible = false
      appStore.download.expanded = false
      appStore.downloadQueue = []
    }
  }, 4500)
}

async function pumpDownloadQueue() {
  if (queuePumpRunning) return
  queuePumpRunning = true
  try {
    while (true) {
      const next = appStore.downloadQueue.find((i) => i.status === 'queued')
      if (!next) break
      const exec = queueExecutors.get(next.id)
      if (!exec) {
        next.status = 'cancelled'
        continue
      }
      next.status = 'downloading'
      appStore.download.visible = true
      appStore.download.active = true
      appStore.download.stageText = next.title
      if (hideTimer) {
        clearTimeout(hideTimer)
        hideTimer = null
      }
      try {
        await exec.run()
        if ((next.status as DownloadQueueItem['status']) === 'downloading') {
          next.status = 'done'
        }
      } catch (err) {
        const msg = extractErrorMessage(err)
        if (
          (next.status as DownloadQueueItem['status']) === 'cancelled' ||
          msg.toLowerCase().includes('cancelled')
        ) {
          next.status = 'cancelled'
        } else {
          next.status = 'failed'
          next.error = msg
        }
      } finally {
        queueExecutors.delete(next.id)
      }
    }
  } finally {
    queuePumpRunning = false
    if (!hasPendingQueueTasks()) {
      appStore.download.active = false
      appStore.download.slots = []
      const doneCount = appStore.downloadQueue.filter((i) => i.status === 'done').length
      const failCount = appStore.downloadQueue.filter((i) => i.status === 'failed').length
      if (doneCount > 0 || failCount > 0) {
        appStore.download.lastSummary =
          failCount > 0
            ? tr(`已完成 ${doneCount} 项 · 失败 ${failCount} 项`, `${doneCount} completed · ${failCount} failed`)
            : tr(`队列已完成（共 ${doneCount} 项）`, `Queue completed (${doneCount} item(s))`)
      }
      scheduleQueueAutoHide()
    }
  }
}

export function enqueueDownloadTask(
  meta: Omit<DownloadQueueItem, 'id' | 'status'>,
  run: () => Promise<void>,
  onCancel?: () => void,
): number | null {
  if (meta.key && getQueueStatusByKey(meta.key)) {
    return null
  }
  const id = queueSeq++
  appStore.downloadQueue.push({
    ...meta,
    id,
    status: 'queued',
  })
  queueExecutors.set(id, { run, onCancel })
  if (hideTimer) {
    clearTimeout(hideTimer)
    hideTimer = null
  }
  appStore.download.visible = true
  // Auto-expand when user queues 2+ items so the full merged list is immediately clear
  if (appStore.downloadQueue.filter((i) => i.status === 'queued' || i.status === 'downloading').length >= 2) {
    appStore.download.expanded = true
  }
  void pumpDownloadQueue()
  return id
}

export async function removeOrCancelQueueTask(id: number) {
  const idx = appStore.downloadQueue.findIndex((i) => i.id === id)
  if (idx < 0) return
  const item = appStore.downloadQueue[idx]
  const exec = queueExecutors.get(id)

  if (item.status === 'queued') {
    queueExecutors.delete(id)
    appStore.downloadQueue.splice(idx, 1)
    exec?.onCancel?.()
    if (appStore.downloadQueue.length === 0 && !appStore.download.active) {
      appStore.download.visible = false
      appStore.download.expanded = false
    }
    return
  }

  if (item.status === 'downloading') {
    item.status = 'cancelled'
    exec?.onCancel?.()
    await api.taskCancel().catch(() => {})
    return
  }

  // Done / failed / cancelled: remove from list
  appStore.downloadQueue.splice(idx, 1)
  if (appStore.downloadQueue.length === 0 && !appStore.download.active && appStore.download.failures.length === 0) {
    appStore.download.visible = false
    appStore.download.expanded = false
  }
}

export async function cancelAllQueueTasks() {
  const hadActive = appStore.downloadQueue.some((i) => i.status === 'downloading') || appStore.download.active
  for (const item of [...appStore.downloadQueue]) {
    if (item.status === 'queued') {
      const exec = queueExecutors.get(item.id)
      queueExecutors.delete(item.id)
      exec?.onCancel?.()
    } else if (item.status === 'downloading') {
      item.status = 'cancelled'
      queueExecutors.get(item.id)?.onCancel?.()
    }
  }
  appStore.downloadQueue = appStore.downloadQueue.filter((i) => i.status === 'done')
  if (hadActive) {
    await api.taskCancel().catch(() => {})
  }
  if (appStore.downloadQueue.length === 0) {
    appStore.download.active = false
    appStore.download.visible = false
    appStore.download.expanded = false
    appStore.download.slots = []
  }
}

export function clearFinishedQueueTasks() {
  appStore.downloadQueue = appStore.downloadQueue.filter(
    (i) => i.status === 'queued' || i.status === 'downloading',
  )
  appStore.download.failures = []
  if (appStore.downloadQueue.length === 0 && !appStore.download.active) {
    appStore.download.visible = false
    appStore.download.expanded = false
  }
}

export async function applyBackgroundAndExtract(
  url: string,
  kind: 'default' | 'image' | 'video',
) {
  appStore.backgroundKind = kind
  appStore.backgroundUrl = url
  appStore.hasCustomBackground = kind !== 'default'
  if (kind !== 'video') {
    const extracted = await extractPaletteFromImage(url)
    appStore.palette = extracted
    applyPaletteToDocument(extracted, appStore.glassMode, appStore.glassOpacity, appStore.reliefStrength)
  } else {
    applyPaletteToDocument(appStore.palette, appStore.glassMode, appStore.glassOpacity, appStore.reliefStrength)
  }
}

export function extractFromVideoFrame(video: HTMLVideoElement, includeRelief = true) {
  if (!video || video.readyState < 2 || video.videoWidth === 0) return
  const extracted = extractPaletteFromSource(video, includeRelief)
  if (!includeRelief && appStore.palette.reliefDataUrl) {
    extracted.reliefDataUrl = appStore.palette.reliefDataUrl
  }
  appStore.palette = extracted
  applyPaletteToDocument(extracted, appStore.glassMode, appStore.glassOpacity, appStore.reliefStrength)
}

export function setGlassMode(mode: UiStyleMode) {
  appStore.glassMode = mode
  localStorage.setItem('wml-glass-mode', mode)
  applyPaletteToDocument(appStore.palette, mode, appStore.glassOpacity, appStore.reliefStrength)
}

export function setGlassOpacity(val: number) {
  appStore.glassOpacity = val
  localStorage.setItem('wml-glass-opacity', String(val))
  applyPaletteToDocument(appStore.palette, appStore.glassMode, val, appStore.reliefStrength)
}

export function toggleSidebar() {
  appStore.sidebarCollapsed = !appStore.sidebarCollapsed
  localStorage.setItem('wml-sidebar-collapsed', appStore.sidebarCollapsed ? '1' : '0')
}

export function setLiveVideoPalette(enabled: boolean) {
  appStore.liveVideoPalette = enabled
  localStorage.setItem('wml-live-video-palette', enabled ? '1' : '0')
}

export function setReliefStrength(val: number) {
  appStore.reliefStrength = val
  localStorage.setItem('wml-relief', String(val))
  applyPaletteToDocument(appStore.palette, appStore.glassMode, appStore.glassOpacity, val)
}

export async function loadSavedBackground() {
  try {
    const info = await api.bgGet()
    if (info.url && (info.kind === 'image' || info.kind === 'video')) {
      await applyBackgroundAndExtract(info.url, info.kind)
      return
    }
  } catch {
    // fallback to built-in Irises
  }
  await applyBackgroundAndExtract(defaultIrisesBg, 'default')
}

export async function refreshBootstrap() {
  const data: BootstrapData = await api.bootstrap()
  appStore.version = data.version
  appStore.os = data.os
  appStore.arch = data.arch
  appStore.config = data.config
  appStore.paths = data.paths
  appStore.selectedInstance = data.selected_instance ?? null
  appStore.instances = data.instances
  appStore.selectedAccount = data.selected_account ?? null
  appStore.accounts = data.accounts
  appStore.runningGame = {
    running: data.running_game.running,
    launching: false,
    instance: data.running_game.instance,
  }
  uiLang.value = resolveUiLang(data.config.language)
  appStore.ready = true

  if (appStore.selectedAccount || appStore.accounts.length > 0) {
    const activeAcc =
      appStore.accounts.find((a) => a.username === appStore.selectedAccount) ?? appStore.accounts[0]
    const cachedName = appStore.skinProfile?.profile?.name
    if (!appStore.skinProfile || (activeAcc && cachedName && cachedName.toLowerCase() !== activeAcc.username.toLowerCase())) {
      refreshSkinProfile(false).catch(() => {})
    }
  } else {
    setSkinProfile(null)
  }
}

export function setSkinProfile(data: SkinProfileData | null) {
  appStore.skinProfile = data ? { ...data } : null
  saveCachedSkinToStorage(data)
}

export async function refreshSkinProfile(forceRefresh = false) {
  if (!appStore.selectedAccount && appStore.accounts.length === 0) {
    setSkinProfile(null)
    return
  }
  try {
    const data = await api.skinProfile(forceRefresh)
    setSkinProfile(data)
  } catch {
    // Non-fatal: keep cached avatar on network error
  }
}

export function openInstanceLogs(instanceName?: string) {
  const target = instanceName ?? appStore.runningGame.instance ?? appStore.selectedInstance
  if (target) {
    appStore.selectedInstanceDetail = target
    appStore.instanceDetailTab = 'logs'
  }
  appStore.activeTab = 'instances'
}

export function openSettingsSection(section: SettingsSubTab) {
  appStore.settingsSubTab = section
  appStore.activeTab = 'settings'
}

function classifyLogLevel(line: string, stream: 'stdout' | 'stderr'): LogEntryLine['level'] {
  if (stream === 'stderr' || /\[.*ERROR\]|\bERROR\b|Exception|Caused by:/i.test(line)) return 'ERROR'
  if (/\[.*WARN\]|\bWARN\b/i.test(line)) return 'WARN'
  if (/\[.*INFO\]|\bINFO\b/i.test(line)) return 'INFO'
  return 'OTHER'
}

function translateStage(code: string): string {
  const map: Record<string, [string, string]> = {
    fetch_manifest: ['获取版本清单', 'Fetching version manifest'],
    download_client_jar: ['下载客户端 JAR', 'Downloading client JAR'],
    install_loader: ['安装模组加载器', 'Installing mod loader'],
    upgrade_loader: ['升级模组加载器', 'Upgrading mod loader'],
    download_libraries: ['下载依赖库', 'Downloading libraries'],
    extract_natives: ['解压原生库', 'Extracting natives'],
    download_assets: ['下载游戏资源', 'Downloading assets'],
    finalize_instance: ['写入实例配置', 'Finalizing instance'],
    extract_modpack: ['解压整合包', 'Extracting modpack'],
    download_modpack_files: ['下载整合包文件', 'Downloading modpack files'],
    apply_overrides: ['应用整合包覆盖文件', 'Applying overrides'],
    fetch_java_catalog: ['获取 Mojang Java 清单', 'Fetching Java catalog'],
    download_java_runtime: ['下载官方 Java 运行时', 'Downloading Java runtime'],
    finalize_java_runtime: ['配置 Java 运行时', 'Finalizing Java runtime'],
    game_launching: ['正在启动游戏', 'Launching Minecraft'],
  }
  const pair = map[code]
  return pair ? tr(pair[0], pair[1]) : code
}

function handleCoreEvent(ev: CoreEvent) {
  const dl = appStore.download
  switch (ev.event) {
    case 'stage_started': {
      if (ev.code === 'game_launching') {
        // Launching handoff: never revive or pin the download drawer once file prep is complete
        if (!dl.active && dl.failures.length === 0) {
          if (hideTimer) {
            clearTimeout(hideTimer)
            hideTimer = null
          }
          dl.visible = false
          dl.expanded = false
        }
        break
      }
      if (hideTimer) {
        clearTimeout(hideTimer)
        hideTimer = null
      }
      dl.stageStep = ev.step
      dl.stageTotal = ev.total
      dl.stageText = translateStage(ev.code)
      dl.visible = true
      dl.active = true
      break
    }
    case 'transfer_progress': {
      if (hideTimer) {
        clearTimeout(hideTimer)
        hideTimer = null
      }
      dl.visible = true
      dl.active = !ev.finished
      dl.downloadedBytes = ev.downloaded_bytes
      dl.totalBytes = ev.total_bytes
      dl.speedBps = ev.speed_bps
      dl.totalItems = 1
      dl.completedItems = ev.finished ? 1 : 0
      dl.slots = ev.finished
        ? []
        : [
            {
              slot: 0,
              label: ev.label,
              downloadedBytes: ev.downloaded_bytes,
              totalBytes: ev.total_bytes,
              speedBps: ev.speed_bps,
              attempt: ev.attempt,
              maxAttempts: ev.max_attempts,
              active: true,
            },
          ]
      break
    }
    case 'batch_started': {
      if (hideTimer) {
        clearTimeout(hideTimer)
        hideTimer = null
      }
      dl.visible = true
      dl.active = true
      dl.batchId = ev.batch_id
      dl.stageKind = ev.stage_kind
      dl.stageText = translateStage(ev.stage_kind)
      dl.totalItems = ev.total_items
      dl.completedItems = 0
      dl.downloadedBytes = 0
      dl.totalBytes = ev.total_bytes
      dl.speedBps = 0
      dl.etaSecs = undefined
      dl.failedItems = 0
      dl.retryingItems = 0
      dl.failures = []
      dl.lastSummary = ''
      const slotCount = Math.min(ev.concurrency, appStore.config?.progress_slots ?? 5)
      dl.slots = Array.from({ length: Math.max(1, slotCount) }, (_, idx) => ({
        slot: idx,
        label: '',
        downloadedBytes: 0,
        totalBytes: undefined,
        speedBps: 0,
        attempt: 1,
        maxAttempts: 3,
        active: false,
      }))
      break
    }
    case 'worker_slot_updated': {
      if (ev.batch_id !== dl.batchId) break
      if (ev.slot < dl.slots.length) {
        dl.slots[ev.slot] = {
          slot: ev.slot,
          label: ev.label,
          downloadedBytes: ev.downloaded_bytes,
          totalBytes: ev.total_bytes,
          speedBps: ev.speed_bps,
          attempt: ev.attempt,
          maxAttempts: ev.max_attempts,
          active: true,
        }
      }
      break
    }
    case 'worker_slot_cleared': {
      if (ev.batch_id !== dl.batchId) break
      if (ev.slot < dl.slots.length) {
        dl.slots[ev.slot].active = false
        dl.slots[ev.slot].label = ''
      }
      break
    }
    case 'batch_progress': {
      if (ev.batch_id !== dl.batchId) break
      dl.completedItems = ev.completed_items
      dl.totalItems = ev.total_items
      dl.downloadedBytes = ev.downloaded_bytes
      dl.totalBytes = ev.total_bytes
      dl.speedBps = ev.speed_bps
      dl.etaSecs = ev.eta_secs
      dl.failedItems = ev.failed_items
      dl.retryingItems = ev.retrying_items
      break
    }
    case 'batch_finished': {
      dl.active = false
      dl.slots = []
      dl.failures = ev.failures ?? []
      dl.failedItems = ev.failed_items
      const secs = (ev.elapsed_ms / 1000).toFixed(1)
      dl.lastSummary = tr(
        `新下载 ${ev.downloaded_items} 项 · 缓存 ${ev.cached_items} 项 · ${secs}s`,
        `${ev.downloaded_items} downloaded · ${ev.cached_items} cached · ${secs}s`,
      )
      if (dl.failures.length > 0) {
        dl.expanded = true
        pushToast(
          'error',
          tr(
            `下载完成，但有 ${dl.failures.length} 个文件失败，请查看左下角错误明细。`,
            `Download finished with ${dl.failures.length} failure(s). Check details at bottom-left.`,
          ),
        )
      } else if (!hasPendingQueueTasks()) {
        scheduleQueueAutoHide()
      }
      break
    }
    case 'device_code_prompt': {
      appStore.deviceCode = {
        active: true,
        verificationUri: ev.verification_uri,
        userCode: ev.user_code,
      }
      break
    }
    case 'game_log_line': {
      const now = new Date()
      const ts = now.toTimeString().slice(0, 8)
      appStore.logs.push({
        id: logSeq++,
        stream: ev.stream,
        level: classifyLogLevel(ev.line, ev.stream),
        line: ev.line,
        ts,
      })
      if (appStore.logs.length > 2000) {
        appStore.logs.splice(0, appStore.logs.length - 1500)
      }
      break
    }
    case 'finished': {
      if (!hasPendingQueueTasks()) {
        dl.active = false
        if (dl.failures.length === 0) {
          scheduleQueueAutoHide()
        }
      }
      break
    }
  }
}

let listenersRegistered = false

export async function initAppListeners() {
  if (listenersRegistered) return
  listenersRegistered = true
  document.documentElement.classList.remove('dark')

  await listen<CoreEvent>('wml://core-event', (event) => {
    handleCoreEvent(event.payload)
  })

  await listen('wml://task-cancelled', () => {
    const stillQueued = appStore.downloadQueue.some((i) => i.status === 'queued')
    if (!stillQueued) {
      if (hideTimer) {
        clearTimeout(hideTimer)
        hideTimer = null
      }
      appStore.download.active = false
      if (appStore.downloadQueue.length === 0) {
        appStore.download.visible = false
        appStore.download.expanded = false
      }
      appStore.download.slots = []
      appStore.download.failures = []
    }
    pushToast('warn', tr('已终止当前下载任务', 'Cancelled active download task'))
  })

  await listen<GameLifecycleEvent>('wml://game-state', (event) => {
    const p = event.payload
    const dismissFinishedDownload = () => {
      if (!appStore.download.active && appStore.download.failures.length === 0) {
        if (hideTimer) {
          clearTimeout(hideTimer)
          hideTimer = null
        }
        appStore.download.visible = false
        appStore.download.expanded = false
      }
    }
    if (p.state === 'launching') {
      appStore.logs = []
      appStore.runningGame = { running: false, launching: true, instance: p.instance }
    } else if (p.state === 'running') {
      appStore.runningGame = { running: true, launching: false, instance: p.instance }
      dismissFinishedDownload()
      if (appStore.activeTab !== 'showcase') {
        openInstanceLogs(p.instance)
      }
      pushToast('info', tr(`正在运行: ${p.instance}`, `Running: ${p.instance}`))
      refreshBootstrap().catch(() => {})
    } else if (p.state === 'stopped') {
      appStore.runningGame = { running: false, launching: false, instance: undefined }
      dismissFinishedDownload()
      pushToast('success', tr(`游戏已退出 (${p.instance})`, `Game exited (${p.instance})`))
    } else if (p.state === 'crashed') {
      appStore.runningGame = { running: false, launching: false, instance: undefined }
      dismissFinishedDownload()
      const extra = p.bundle_path ? ` — ${p.bundle_path}` : ''
      pushToast(
        'error',
        tr(
          `游戏异常退出 (退出码 ${p.exit_code ?? -1})${extra}`,
          `Game crashed (exit ${p.exit_code ?? -1})${extra}`,
        ),
      )
    }
  })

  try {
    await Promise.all([refreshBootstrap(), loadSavedBackground()])
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

export async function requestSmartLaunch(instanceName: string) {
  try {
    const report = await api.instPreflight(instanceName)
    if (report.ok) {
      await api.instLaunch(instanceName, false)
    } else {
      appStore.preflightReport = report
    }
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}
