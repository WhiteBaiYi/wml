<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from 'vue'
import { open, save } from '@tauri-apps/plugin-dialog'
import {
  Archive,
  ArrowLeft,
  ArrowUpCircle,
  Box,
  Check,
  ChevronDown,
  ChevronUp,
  Clock,
  Cpu,
  Download,
  ExternalLink,
  FolderOpen,
  Gamepad2,
  Globe,
  HardDrive,
  Image,
  Layers,
  Loader2,
  Monitor,
  Package,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  ScrollText,
  Search,
  Server,
  Sparkles,
  Square,
  Star,
  Trash2,
  Upload,
  X,
} from 'lucide-vue-next'
import NewInstanceModal from '../components/NewInstanceModal.vue'
import McBlockIcon from '../components/McBlockIcon.vue'
import {
  api,
  extractErrorMessage,
  formatBytes,
  type ContentPackEntry,
  type InstalledMod,
  type Instance,
  type InstanceDetailData,
  type LoaderUpgradeCheck,
  type ManualCurseForgeMod,
  type ModSearchPage,
  type ModUpdateStatus,
  type ServerEntry,
  type WorldInfo,
} from '../lib/api'
import {
  appStore,
  enqueueDownloadTask,
  getQueueStatusByKey,
  openInstanceLogs,
  pushToast,
  refreshBootstrap,
  removeOrCancelQueueTask,
  requestSmartLaunch,
  type InstanceDetailTab,
} from '../lib/state'
import { tr } from '../lib/i18n'

const showNewModal = ref(false)
const detailTab = computed<InstanceDetailTab>({
  get: () => appStore.instanceDetailTab,
  set: (v) => {
    appStore.instanceDetailTab = v
  },
})
const detailLoading = ref(false)
const detail = ref<InstanceDetailData | null>(null)
const showAdvanced = ref(false)

// Live Instance Game Logs (moved from old Tools page into Instances!)
const logFilter = ref<'ALL' | 'INFO' | 'WARN' | 'ERROR'>('ALL')
const logQuery = ref('')
const autoScrollLogs = ref(true)
const logBoxRef = ref<HTMLElement | null>(null)
const exportingLogs = ref(false)
const stoppingGame = ref(false)

const filteredLogs = computed(() => {
  const q = logQuery.value.trim().toLowerCase()
  return appStore.logs.filter((entry) => {
    if (logFilter.value !== 'ALL' && entry.level !== logFilter.value) return false
    if (q && !entry.line.toLowerCase().includes(q)) return false
    return true
  })
})

const isDetailRunning = computed(
  () =>
    appStore.runningGame.running &&
    Boolean(detail.value && appStore.runningGame.instance === detail.value.instance.name),
)

async function stopRunningGame() {
  stoppingGame.value = true
  try {
    await api.instStop()
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    stoppingGame.value = false
  }
}

async function exportInstanceLogs() {
  exportingLogs.value = true
  try {
    const picked = await save({
      defaultPath: `${detail.value?.instance.name ?? 'wml'}-diagnostics.zip`,
      filters: [{ name: 'ZIP Archive', extensions: ['zip'] }],
    })
    if (!picked) return
    const out = await api.logExport(picked, detail.value?.instance.name ?? appStore.selectedInstance ?? undefined)
    pushToast('success', tr(`脱敏诊断包已导出：${out}`, `Exported diagnostic bundle: ${out}`))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    exportingLogs.value = false
  }
}

const maxMem = ref(4096)
const minMem = ref(512)
const javaSel = ref('auto')
const javaAutoDl = ref<'inherit' | 'true' | 'false'>('inherit')
const isolated = ref(true)
const winW = ref('')
const winH = ref('')
const fullscreen = ref<'inherit' | 'true' | 'false'>('inherit')
const fsW = ref('')
const fsH = ref('')
const graphicsBackend = ref<'default' | 'vulkan' | 'opengl'>('default')
const vulkanValidation = ref(false)
const renderDebugLabels = ref(false)
const extraJvm = ref('')
const jfrProfile = ref(false)
const lwjglMode = ref<'inherit' | 'bundled' | 'system' | 'custom'>('inherit')
const lwjglPath = ref('')
const openalMode = ref<'inherit' | 'bundled' | 'system' | 'custom'>('inherit')
const openalPath = ref('')
const qpWorld = ref('')
const qpServer = ref('')
const qpRealms = ref('')
const qpLog = ref('')
const demoMode = ref(false)
const disableMultiplayer = ref(false)
const disableChat = ref(false)
const proxyHost = ref('')
const proxyPort = ref('')
const extraGameArgs = ref('')
const savingSettings = ref(false)

const supportsGraphicsBackend = computed(() => {
  const ver = detail.value?.instance.minecraft_version?.trim() ?? ''
  const parts = ver.split('.')
  const major = Number.parseInt(parts[0] ?? '', 10)
  const minor = Number.parseInt((parts[1] ?? '').split('-')[0] ?? '', 10)
  if (Number.isNaN(major)) return false
  return major > 26 || (major === 26 && !Number.isNaN(minor) && minor >= 4)
})

const upgradeCheck = ref<LoaderUpgradeCheck | null>(null)
const upgrading = ref(false)

const exportingPack = ref(false)
const exportIncludeLocal = ref(true)
const exportIncludeSaves = ref(false)

const modsLoading = ref(false)
const mods = ref<InstalledMod[]>([])
const pendingMods = ref<ManualCurseForgeMod[]>([])
const modUpdates = ref<ModUpdateStatus[]>([])
const modBusy = ref(false)

const installedModSlugs = computed(() => {
  const s = new Set<string>()
  for (const m of mods.value) {
    if (m.slug) s.add(m.slug.toLowerCase())
  }
  return s
})

// Local Content Management sub-tab (pure local management, zero online browser mixed in!)
const manageSub = ref<'mods' | 'worlds' | 'servers' | 'resourcepack' | 'shader'>('mods')
const worlds = ref<WorldInfo[]>([])
const servers = ref<ServerEntry[]>([])
const newServerName = ref('')
const newServerAddr = ref('')
const newServerTex = ref<'prompt' | 'enabled' | 'disabled'>('prompt')
const packs = ref<ContentPackEntry[]>([])
const packBusy = ref(false)

// Unified Online Download sub-tab (Mods / Resource Packs / Shaders with cover icons & merged collapsible queue)
const downloadKind = ref<'mod' | 'resourcepack' | 'shader'>('mod')
const downloadQuery = ref('')
const downloadPage = ref<ModSearchPage | null>(null)
const downloadSearching = ref(false)
const brokenIcons = ref<Record<string, boolean>>({})
const optimisticInstalled = ref<Record<string, boolean>>({})

const activeOnlineInstallCount = computed(
  () => appStore.downloadQueue.filter((i) => i.status === 'queued' || i.status === 'downloading').length,
)

function downloadItemKey(kind: 'mod' | 'resourcepack' | 'shader', slug: string): string {
  const inst = detail.value?.instance.name ?? ''
  return `${inst}:${kind}:${slug.toLowerCase()}`
}

function getOnlineItemQueueStatus(kind: 'mod' | 'resourcepack' | 'shader', slug: string) {
  return getQueueStatusByKey(downloadItemKey(kind, slug))
}

function cancelOnlineItemFromQueue(kind: 'mod' | 'resourcepack' | 'shader', slug: string) {
  const key = downloadItemKey(kind, slug)
  const item = appStore.downloadQueue.find(
    (i) => i.key === key && (i.status === 'queued' || i.status === 'downloading'),
  )
  if (item) {
    void removeOrCancelQueueTask(item.id)
  }
}

function isOnlineItemInstalled(kind: 'mod' | 'resourcepack' | 'shader', slug: string): boolean {
  const key = downloadItemKey(kind, slug)
  if (optimisticInstalled.value[key]) return true
  const lower = slug.toLowerCase()
  return kind === 'mod' ? installedModSlugs.value.has(lower) : installedPackSlugs.value.has(lower)
}

const installedPackSlugs = computed(() => {
  const s = new Set<string>()
  for (const p of packs.value) {
    if (p.slug) s.add(p.slug.toLowerCase())
  }
  return s
})

function joinSubdir(base: string, sub: string): string {
  const sep = base.includes('\\') ? '\\' : '/'
  return `${base.replace(/[\\/]+$/, '')}${sep}${sub}`
}

async function openInstanceFolder(sub?: string) {
  if (!detail.value) return
  const target = sub ? joinSubdir(detail.value.game_dir, sub) : detail.value.game_dir
  try {
    await api.openPath(target, true)
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function pickCustomGameDir() {
  if (!detail.value) return
  const picked = await open({ directory: true, multiple: false })
  if (typeof picked !== 'string') return
  try {
    await api.instSet(detail.value.instance.name, { game_dir: picked })
    await refreshDetailSilent(detail.value.instance.name)
    pushToast('success', tr(`已修改该实例的游戏文件夹为：${picked}`, `Updated instance game folder to: ${picked}`))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function resetCustomGameDir() {
  if (!detail.value) return
  try {
    await api.instSet(detail.value.instance.name, { game_dir: 'inherit' })
    await refreshDetailSilent(detail.value.instance.name)
    pushToast('info', tr('已恢复该实例的默认游戏文件夹', 'Restored default instance game folder'))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

const selectedName = computed({
  get: () => appStore.selectedInstanceDetail,
  set: (v: string | null) => {
    appStore.selectedInstanceDetail = v
  },
})

function loaderPillClass(loader: Instance['loader']): string {
  switch (loader) {
    case 'fabric':
      return 'bg-ochre-500/15 text-ochre-600'
    case 'neoforge':
      return 'bg-clay-500/15 text-clay-600'
    case 'forge':
      return 'bg-iris-500/15 text-iris-600'
    case 'quilt':
      return 'bg-iris-400/18 text-iris-700'
    default:
      return 'bg-sage-500/16 text-sage-600'
  }
}

function syncSettingsFromDetail(d: InstanceDetailData) {
  const cfg = d.instance_config ?? {}
  maxMem.value = cfg.max_memory_mb ?? d.effective_max_memory_mb
  minMem.value = cfg.min_memory_mb ?? d.effective_min_memory_mb
  javaSel.value = cfg.java?.selection || 'auto'
  javaAutoDl.value =
    cfg.java?.auto_download === undefined
      ? 'inherit'
      : cfg.java.auto_download
        ? 'true'
        : 'false'
  isolated.value = cfg.isolated ?? d.effective_isolated
  winW.value = cfg.window_width ? String(cfg.window_width) : ''
  winH.value = cfg.window_height ? String(cfg.window_height) : ''
  fullscreen.value =
    cfg.fullscreen === undefined
      ? 'inherit'
      : cfg.fullscreen
        ? 'true'
        : 'false'
  fsW.value = cfg.fullscreen_width ? String(cfg.fullscreen_width) : ''
  fsH.value = cfg.fullscreen_height ? String(cfg.fullscreen_height) : ''
  const gb = (cfg.graphics_backend ?? 'default').toLowerCase()
  graphicsBackend.value = gb === 'vulkan' || gb === 'opengl' ? gb : 'default'
  vulkanValidation.value = Boolean(cfg.vulkan_validation)
  renderDebugLabels.value = Boolean(cfg.render_debug_labels)
  extraJvm.value = (cfg.extra_jvm_args ?? []).join(' ')
  jfrProfile.value = Boolean(cfg.jfr_profile)

  const lw = cfg.native_libs?.lwjgl
  lwjglMode.value =
    lw === 'bundled' || lw === 'system' || lw === 'custom' ? lw : 'inherit'
  lwjglPath.value = cfg.native_libs?.lwjgl_path ?? ''

  const oa = cfg.native_libs?.openal
  openalMode.value =
    oa === 'bundled' || oa === 'system' || oa === 'custom' ? oa : 'inherit'
  openalPath.value = cfg.native_libs?.openal_path ?? ''

  qpWorld.value = cfg.quick_play?.qpWorld ?? ''
  qpServer.value = cfg.quick_play?.qpServerAddress ?? ''
  qpRealms.value = cfg.quick_play?.qpRealmsID ?? ''
  qpLog.value = cfg.quick_play?.qpLogFile ?? ''
  demoMode.value = Boolean(cfg.demo)
  disableMultiplayer.value = Boolean(cfg.disable_multiplayer)
  disableChat.value = Boolean(cfg.disable_chat)
  proxyHost.value = cfg.proxy_host ?? ''
  proxyPort.value = cfg.proxy_port ? String(cfg.proxy_port) : ''
  extraGameArgs.value = (cfg.extra_game_args ?? []).join(' ')
}

function openDetail(name: string) {
  detailTab.value = 'overview'
  upgradeCheck.value = null
  modUpdates.value = []
  downloadPage.value = null
  optimisticInstalled.value = {}
  selectedName.value = name
}

async function loadDetail(name: string) {
  detailLoading.value = true
  try {
    const d = await api.instInfo(name)
    detail.value = d
    syncSettingsFromDetail(d)
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
    selectedName.value = null
  } finally {
    detailLoading.value = false
  }
}

async function refreshDetailSilent(name: string, syncForm = true) {
  try {
    const d = await api.instInfo(name)
    if (detail.value && detail.value.instance.name !== name) return
    detail.value = d
    if (syncForm) syncSettingsFromDetail(d)
  } catch {
    // Non-fatal silent refresh
  }
}

async function saveSettings() {
  if (!detail.value) return
  savingSettings.value = true
  try {
    const safeMin = Math.min(minMem.value, maxMem.value)
    minMem.value = safeMin
    const lwVal = lwjglMode.value === 'custom' ? lwjglPath.value.trim() || 'bundled' : lwjglMode.value
    const oaVal = openalMode.value === 'custom' ? openalPath.value.trim() || 'bundled' : openalMode.value
    await api.instSet(detail.value.instance.name, {
      java_selection: javaSel.value.trim() || 'auto',
      java_auto_download: javaAutoDl.value,
      max_memory_mb: String(maxMem.value),
      min_memory_mb: String(safeMin),
      isolated: isolated.value,
      window_width: String(winW.value ?? '').trim() || 'inherit',
      window_height: String(winH.value ?? '').trim() || 'inherit',
      fullscreen: fullscreen.value,
      fullscreen_width: String(fsW.value ?? '').trim() || 'inherit',
      fullscreen_height: String(fsH.value ?? '').trim() || 'inherit',
      graphics_backend: graphicsBackend.value,
      vulkan_validation: vulkanValidation.value,
      render_debug_labels: renderDebugLabels.value,
      demo: demoMode.value,
      disable_multiplayer: disableMultiplayer.value,
      disable_chat: disableChat.value,
      jfr_profile: jfrProfile.value,
      proxy_host: proxyHost.value.trim(),
      proxy_port: String(proxyPort.value ?? '').trim() || 'inherit',
      extra_jvm_args: extraJvm.value.trim() || 'inherit',
      extra_game_args: extraGameArgs.value.trim() || 'inherit',
      lwjgl: lwVal,
      openal: oaVal,
      qp_world: qpWorld.value.trim() || null,
      qp_server: qpServer.value.trim() || null,
      qp_realms: qpRealms.value.trim() || null,
      qp_log: qpLog.value.trim() || null,
      clear_qp: !qpWorld.value.trim() && !qpServer.value.trim() && !qpRealms.value.trim() && !qpLog.value.trim(),
    })
    await refreshDetailSilent(detail.value.instance.name, true)
    await refreshBootstrap()
    pushToast('success', tr('实例配置已保存', 'Instance settings saved'))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    savingSettings.value = false
  }
}

async function pickCustomPath(target: 'java' | 'lwjgl' | 'openal') {
  const picked = await open({
    multiple: false,
    directory: target === 'lwjgl',
  })
  if (typeof picked !== 'string') return
  if (target === 'java') javaSel.value = picked
  if (target === 'lwjgl') {
    lwjglMode.value = 'custom'
    lwjglPath.value = picked
  }
  if (target === 'openal') {
    openalMode.value = 'custom'
    openalPath.value = picked
  }
}

async function checkUpgrade() {
  if (!detail.value) return
  upgrading.value = true
  try {
    upgradeCheck.value = await api.instCheckUpgrade(detail.value.instance.name)
    if (upgradeCheck.value.up_to_date) {
      pushToast('info', tr('当前加载器已是最新版本', 'Loader is already up to date'))
    }
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    upgrading.value = false
  }
}

async function applyUpgrade() {
  if (!detail.value) return
  upgrading.value = true
  try {
    const res = await api.instUpgrade(detail.value.instance.name, upgradeCheck.value?.target_version)
    pushToast('success', tr(`加载器已升级至 ${res.new_version}`, `Upgraded loader to ${res.new_version}`))
    upgradeCheck.value = null
    await refreshDetailSilent(detail.value.instance.name, true)
    await refreshBootstrap()
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    upgrading.value = false
  }
}

async function exportPack() {
  if (!detail.value) return
  const picked = await save({
    defaultPath: `${detail.value.instance.name}.mrpack`,
    filters: [{ name: 'Modrinth Modpack', extensions: ['mrpack'] }],
  })
  if (!picked) return
  exportingPack.value = true
  try {
    const rep = await api.instExportMrpack({
      target: detail.value.instance.name,
      outputPath: picked,
      includeLocal: exportIncludeLocal.value,
      includeSaves: exportIncludeSaves.value,
    })
    pushToast(
      'success',
      tr(
        `已导出整合包（${rep.indexed_files} 个 Modrinth 索引 + ${rep.override_files} 个覆盖文件）`,
        `Exported modpack (${rep.indexed_files} indexed + ${rep.override_files} overrides)`,
      ),
    )
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    exportingPack.value = false
  }
}

async function launchInstance(name: string) {
  await requestSmartLaunch(name)
}

async function setDefaultInstance(inst: Instance) {
  if (appStore.selectedInstance === inst.name) return
  const prev = appStore.selectedInstance
  appStore.selectedInstance = inst.name
  try {
    await api.instUse(inst.name)
    await refreshBootstrap()
    pushToast('success', tr(`已将「${inst.name}」设为默认实例`, `Set '${inst.name}' as default instance`))
  } catch (err) {
    appStore.selectedInstance = prev
    pushToast('error', extractErrorMessage(err))
  }
}

async function deleteInstance(inst: Instance) {
  if (!window.confirm(tr(`确定要永久删除实例「${inst.name}」及其全部文件吗？`, `Delete instance '${inst.name}' and all its files?`))) {
    return
  }
  try {
    await api.instRemove(inst.name)
    if (selectedName.value === inst.name) selectedName.value = null
    await refreshBootstrap()
    pushToast('info', tr(`已删除实例：${inst.name}`, `Removed instance: ${inst.name}`))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function loadMods(silent = false) {
  if (!detail.value) return
  if (!silent) modsLoading.value = true
  try {
    const res = await api.modList(detail.value.instance.name)
    mods.value = res.mods
    pendingMods.value = res.pending_mods
    if (detail.value) {
      detail.value.content.mods_total = res.mods.length
      detail.value.content.mods_enabled = res.mods.filter((m) => m.enabled).length
    }
  } catch (err) {
    if (!silent) pushToast('error', extractErrorMessage(err))
  } finally {
    if (!silent) modsLoading.value = false
  }
}

async function toggleMod(mod: InstalledMod) {
  if (!detail.value) return
  const nextEnabled = !mod.enabled
  // Optimistic instant UI toggle (no list flicker)
  mod.enabled = nextEnabled
  detail.value.content.mods_enabled += nextEnabled ? 1 : -1
  try {
    const updated = await api.modToggle(detail.value.instance.name, mod.base_filename, nextEnabled)
    mod.filename = updated.filename
    mod.enabled = updated.enabled
  } catch (err) {
    mod.enabled = !nextEnabled
    if (detail.value) detail.value.content.mods_enabled += nextEnabled ? -1 : 1
    pushToast('error', extractErrorMessage(err))
  }
}

async function removeMod(mod: InstalledMod) {
  if (!detail.value) return
  const prevMods = [...mods.value]
  mods.value = mods.value.filter((m) => m.filename !== mod.filename)
  detail.value.content.mods_total = Math.max(0, detail.value.content.mods_total - 1)
  if (mod.enabled) {
    detail.value.content.mods_enabled = Math.max(0, detail.value.content.mods_enabled - 1)
  }
  if (mod.slug) {
    const next = { ...optimisticInstalled.value }
    delete next[downloadItemKey('mod', mod.slug)]
    optimisticInstalled.value = next
  }
  try {
    await api.modRemove(detail.value.instance.name, mod.base_filename)
  } catch (err) {
    mods.value = prevMods
    await loadMods(true)
    pushToast('error', extractErrorMessage(err))
  }
}

async function addLocalJar() {
  if (!detail.value) return
  const picked = await open({
    multiple: true,
    filters: [{ name: 'Minecraft Mod JAR', extensions: ['jar'] }],
  })
  if (!picked) return
  const paths = Array.isArray(picked) ? picked : [picked]
  if (paths.length === 0) return
  modBusy.value = true
  try {
    await api.modAdd(detail.value.instance.name, paths, true)
    await loadMods(true)
    pushToast('success', tr(`已添加 ${paths.length} 个本地 Mod`, `Added ${paths.length} local mod(s)`))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    modBusy.value = false
  }
}

async function searchOnlineDownloads(offset = 0) {
  if (!detail.value) return
  downloadSearching.value = true
  try {
    if (downloadKind.value === 'mod') {
      downloadPage.value = await api.modSearch(
        detail.value.instance.name,
        downloadQuery.value.trim(),
        offset,
        15,
      )
    } else {
      downloadPage.value = await api.packSearch(
        detail.value.instance.name,
        downloadKind.value,
        downloadQuery.value.trim(),
        offset,
        15,
      )
    }
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    downloadSearching.value = false
  }
}

function installOnlineSlug(slug: string, title?: string) {
  if (!detail.value) return
  const instName = detail.value.instance.name
  const kind = downloadKind.value
  const key = downloadItemKey(kind, slug)
  if (getQueueStatusByKey(key) || isOnlineItemInstalled(kind, slug)) return

  const label = title?.trim() || slug
  const kindLabel =
    kind === 'mod'
      ? tr('模组', 'Mod')
      : kind === 'resourcepack'
        ? tr('材质包', 'Resource Pack')
        : tr('光影包', 'Shader')

  enqueueDownloadTask(
    {
      key,
      kind,
      title: label,
      subtitle: `${kindLabel} · ${instName}`,
      instanceName: instName,
      slug,
    },
    async () => {
      if (kind === 'mod') {
        const res = await api.modAdd(instName, [slug], true)
        if (res.failed_targets.length > 0) {
          throw new Error(res.failed_targets[0].reason)
        }
        optimisticInstalled.value = { ...optimisticInstalled.value, [key]: true }
        const addedCount = Math.max(1, res.installed.length)
        if (detail.value && detail.value.instance.name === instName) {
          detail.value.content.mods_total += addedCount
          detail.value.content.mods_enabled += addedCount
        }
        pushToast('success', tr(`已安装模组 ${label}`, `Installed mod ${label}`))
        loadMods(true).catch(() => {})
      } else {
        const res = await api.packAdd(instName, kind, [slug])
        if (res.failed.length > 0) {
          throw new Error(res.failed[0].reason)
        }
        optimisticInstalled.value = { ...optimisticInstalled.value, [key]: true }
        if (detail.value && detail.value.instance.name === instName) {
          if (kind === 'resourcepack') detail.value.content.resource_packs += Math.max(1, res.installed.length)
          else detail.value.content.shader_packs += Math.max(1, res.installed.length)
        }
        pushToast('success', tr(`已安装 ${label}`, `Installed ${label}`))
        if (downloadKind.value === kind) {
          loadLocalPacks(kind).catch(() => {})
        }
      }
    },
  )
}

async function checkOrUpdateMods(checkOnly: boolean) {
  if (!detail.value) return
  modBusy.value = true
  try {
    modUpdates.value = await api.modUpdate(detail.value.instance.name, checkOnly)
    const count = modUpdates.value.filter((u) => (checkOnly ? u.update_available : u.updated)).length
    pushToast(
      count > 0 ? 'success' : 'info',
      checkOnly
        ? tr(`发现 ${count} 个可更新 Mod`, `${count} mod update(s) available`)
        : tr(`已更新 ${count} 个 Mod`, `Updated ${count} mod(s)`),
    )
    if (!checkOnly) await loadMods()
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    modBusy.value = false
  }
}

async function syncPendingMods() {
  if (!detail.value) return
  modBusy.value = true
  try {
    const rep = await api.modPendingSync(detail.value.instance.name)
    await loadMods()
    pushToast(
      rep.remaining === 0 ? 'success' : 'info',
      tr(
        `已自动导入 ${rep.newly_imported} 个文件，剩余 ${rep.remaining} 个待补全`,
        `Imported ${rep.newly_imported} file(s), ${rep.remaining} remaining`,
      ),
    )
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    modBusy.value = false
  }
}

async function loadLocalPacks(kind: 'resourcepack' | 'shader') {
  if (!detail.value) return
  try {
    packs.value = await api.packList(detail.value.instance.name, kind)
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function loadManageContent() {
  if (!detail.value) return
  const target = detail.value.instance.name
  try {
    if (manageSub.value === 'mods') {
      await loadMods()
    } else if (manageSub.value === 'worlds') {
      worlds.value = await api.worldList(target)
    } else if (manageSub.value === 'servers') {
      servers.value = await api.serverList(target)
    } else {
      packs.value = await api.packList(target, manageSub.value)
    }
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function exportWorld(world: WorldInfo) {
  if (!detail.value) return
  const picked = await save({
    defaultPath: `${world.folder}.zip`,
    filters: [{ name: 'ZIP Archive', extensions: ['zip'] }],
  })
  if (!picked) return
  try {
    const out = await api.worldExport(detail.value.instance.name, world.folder, picked)
    pushToast('success', tr(`存档已备份至 ${out}`, `Backed up world to ${out}`))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function removeWorld(world: WorldInfo) {
  if (!detail.value) return
  if (!window.confirm(tr(`确定删除存档「${world.name}」吗？`, `Delete world '${world.name}'?`))) return
  const prev = [...worlds.value]
  worlds.value = worlds.value.filter((w) => w.folder !== world.folder)
  detail.value.content.worlds = Math.max(0, detail.value.content.worlds - 1)
  try {
    await api.worldRemove(detail.value.instance.name, world.folder)
  } catch (err) {
    worlds.value = prev
    await loadManageContent()
    pushToast('error', extractErrorMessage(err))
  }
}

async function addNewServer() {
  if (!detail.value || !newServerName.value.trim() || !newServerAddr.value.trim()) return
  try {
    const added = await api.serverAdd(
      detail.value.instance.name,
      newServerName.value.trim(),
      newServerAddr.value.trim(),
      newServerTex.value,
    )
    newServerName.value = ''
    newServerAddr.value = ''
    servers.value = [...servers.value, added]
    detail.value.content.servers = servers.value.length
    pushToast('success', tr('服务器已添加', 'Server added'))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function removeServer(srv: ServerEntry) {
  if (!detail.value) return
  const prev = [...servers.value]
  servers.value = servers.value.filter((s) => s.index !== srv.index)
  detail.value.content.servers = servers.value.length
  try {
    await api.serverRemove(detail.value.instance.name, String(srv.index))
  } catch (err) {
    servers.value = prev
    await loadManageContent()
    pushToast('error', extractErrorMessage(err))
  }
}

async function addLocalPack() {
  if (!detail.value || (manageSub.value !== 'resourcepack' && manageSub.value !== 'shader')) return
  const picked = await open({
    multiple: true,
    filters: [{ name: 'Pack Archive', extensions: ['zip'] }],
  })
  if (!picked) return
  const list = Array.isArray(picked) ? picked : [picked]
  packBusy.value = true
  try {
    await api.packAdd(detail.value.instance.name, manageSub.value, list)
    await loadManageContent()
    pushToast('success', tr(`已导入 ${list.length} 个资源`, `Imported ${list.length} item(s)`))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    packBusy.value = false
  }
}

async function togglePack(pack: ContentPackEntry) {
  if (!detail.value || (manageSub.value !== 'resourcepack' && manageSub.value !== 'shader')) return
  const kind = manageSub.value
  const nextEnabled = !pack.enabled
  pack.enabled = nextEnabled
  try {
    const updated = await api.packToggle(detail.value.instance.name, kind, pack.filename, nextEnabled)
    pack.filename = updated.filename
    pack.enabled = updated.enabled
  } catch (err) {
    pack.enabled = !nextEnabled
    pushToast('error', extractErrorMessage(err))
  }
}

async function removePack(pack: ContentPackEntry) {
  if (!detail.value || (manageSub.value !== 'resourcepack' && manageSub.value !== 'shader')) return
  const kind = manageSub.value
  const prevPacks = [...packs.value]
  packs.value = packs.value.filter((p) => p.filename !== pack.filename)
  if (kind === 'resourcepack') {
    detail.value.content.resource_packs = Math.max(0, detail.value.content.resource_packs - 1)
  } else {
    detail.value.content.shader_packs = Math.max(0, detail.value.content.shader_packs - 1)
  }
  if (pack.slug) {
    const next = { ...optimisticInstalled.value }
    delete next[downloadItemKey(kind, pack.slug)]
    optimisticInstalled.value = next
  }
  try {
    await api.packRemove(detail.value.instance.name, kind, pack.filename)
  } catch (err) {
    packs.value = prevPacks
    await loadManageContent()
    pushToast('error', extractErrorMessage(err))
  }
}

watch(detailTab, (t) => {
  if (t === 'manage') {
    loadManageContent()
  }
  if (t === 'download') {
    if (downloadKind.value === 'mod') loadMods()
    else loadLocalPacks(downloadKind.value)
    if (!downloadPage.value) {
      searchOnlineDownloads(0)
    }
  }
  if (t === 'logs' && autoScrollLogs.value) {
    nextTick(() => {
      if (logBoxRef.value) logBoxRef.value.scrollTop = logBoxRef.value.scrollHeight
    })
  }
})

watch(manageSub, () => {
  if (detailTab.value === 'manage') {
    loadManageContent()
  }
})

watch(downloadKind, (k) => {
  downloadPage.value = null
  downloadQuery.value = ''
  if (detailTab.value === 'download') {
    if (k === 'mod') loadMods()
    else loadLocalPacks(k)
    searchOnlineDownloads(0)
  }
})

watch(
  () => appStore.logs.length,
  async () => {
    if (!autoScrollLogs.value || detailTab.value !== 'logs') return
    await nextTick()
    if (logBoxRef.value) {
      logBoxRef.value.scrollTop = logBoxRef.value.scrollHeight
    }
  },
)

watch(
  () => appStore.selectedInstanceDetail,
  (val) => {
    if (val) {
      loadDetail(val)
    } else {
      detail.value = null
    }
  },
  { immediate: true },
)

onMounted(() => {})
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col gap-4">
    <!-- LIST VIEW -->
    <template v-if="!selectedName">
      <div class="card flex shrink-0 flex-wrap items-center justify-between gap-3 px-4 py-3">
        <div class="min-w-0">
          <h1 class="glass-title text-lg">{{ tr('实例', 'Instances') }}</h1>
          <p class="truncate text-xs text-muted">
            {{ tr('点击实例管理配置、模组、世界存档、服务器、资源包与实时运行日志', 'Open any instance to manage settings, mods, worlds, servers, packs, and live logs') }}
          </p>
        </div>
        <div class="flex shrink-0 items-center gap-2">
          <button
            v-if="appStore.runningGame.running"
            class="btn-secondary text-xs"
            @click="openInstanceLogs()"
          >
            <ScrollText class="h-3.5 w-3.5 text-sage-600" />
            {{ tr('查看运行日志', 'Live Logs') }}
          </button>
          <button class="btn-primary text-xs" @click="showNewModal = true">
            <Plus class="h-4 w-4" />
            {{ tr('新建实例', 'New Instance') }}
          </button>
        </div>
      </div>

      <div
        v-if="appStore.instances.length > 0"
        class="scroll-stage grid min-h-0 flex-1 auto-rows-max grid-cols-[repeat(auto-fill,minmax(240px,1fr))] gap-4 overflow-y-auto pr-1 pb-8"
      >
        <div
          v-for="inst in appStore.instances"
          :key="inst.name"
          class="card group relative flex cursor-pointer flex-col justify-between overflow-hidden transition-all duration-150 hover:-translate-y-0.5 hover:bg-white/85"
          :class="appStore.selectedInstance === inst.name ? 'ring-2 ring-iris-500/45' : ''"
          @click="openDetail(inst.name)"
        >
          <div class="p-4">
            <div class="flex items-start justify-between gap-2">
              <div class="flex items-start gap-2.5">
                <!-- Fixed Top-Left Default Star Toggle (Gray hollow = unselected, Golden filled = default) -->
                <button
                  type="button"
                  class="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border transition"
                  :class="
                    appStore.selectedInstance === inst.name
                      ? 'border-ochre-500/45 bg-ochre-500/18 text-ochre-500 shadow-sm'
                      : 'border-[color:var(--glass-border-outer)] bg-white/35 text-faint/55 hover:border-ochre-500/35 hover:bg-ochre-500/12 hover:text-ochre-500'
                  "
                  :title="
                    appStore.selectedInstance === inst.name
                      ? tr('当前默认实例', 'Default instance')
                      : tr('点击设为默认实例', 'Set as default instance')
                  "
                  @click.stop="setDefaultInstance(inst)"
                >
                  <Star
                    class="h-3.5 w-3.5 transition-transform duration-150"
                    :class="appStore.selectedInstance === inst.name ? 'fill-current scale-105' : ''"
                  />
                </button>
                <div class="mc-slot shrink-0">
                  <McBlockIcon :kind="inst.loader" :size="36" />
                </div>
              </div>
              <span class="rounded-md bg-black/8 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-muted">
                #{{ inst.id }}
              </span>
            </div>

            <div class="glass-title mt-3 truncate text-base transition group-hover:text-iris-600">
              {{ inst.name }}
            </div>
            <div class="mt-2 flex flex-wrap items-center gap-1.5 font-mono text-[11px]">
              <span class="rounded-md bg-iris-500/14 px-2 py-0.5 font-semibold text-iris-600">
                MC {{ inst.minecraft_version }}
              </span>
              <span class="rounded-md px-2 py-0.5 font-semibold capitalize" :class="loaderPillClass(inst.loader)">
                {{ inst.loader }}
              </span>
            </div>
          </div>

          <div
            class="flex items-center justify-between border-t border-[color:var(--glass-border-outer)] bg-[color:var(--glass-well)] px-4 py-2.5"
            @click.stop
          >
            <button
              class="btn-primary px-3 py-1.5 text-xs"
              :disabled="appStore.runningGame.running || appStore.runningGame.launching"
              @click="launchInstance(inst.name)"
            >
              <Play class="h-3 w-3 fill-current" />
              {{ tr('启动', 'Play') }}
            </button>

            <button
              class="rounded-lg p-1.5 text-faint transition hover:bg-clay-500/15 hover:text-clay-500"
              :title="tr('删除实例', 'Delete instance')"
              @click="deleteInstance(inst)"
            >
              <Trash2 class="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      </div>

      <div v-else class="card mb-4 flex flex-1 flex-col items-center justify-center gap-3 p-10 text-center sm:mb-5">
        <Box class="h-10 w-10 text-faint" />
        <div class="text-sm font-semibold">{{ tr('还没有任何实例', 'No instances installed') }}</div>
        <button class="btn-primary text-xs" @click="showNewModal = true">
          <Plus class="h-4 w-4" />
          {{ tr('新建实例', 'New Instance') }}
        </button>
      </div>
    </template>

    <!-- DETAIL VIEW -->
    <template v-else>
      <div class="card flex shrink-0 flex-wrap items-center justify-between gap-3 px-4 py-3">
        <div class="flex min-w-0 items-center gap-3">
          <button class="btn-secondary shrink-0 px-3 py-1.5 text-xs" @click="selectedName = null">
            <ArrowLeft class="h-4 w-4" />
            {{ tr('返回', 'Back') }}
          </button>
          <div class="min-w-0">
            <h1 class="glass-title truncate text-lg">{{ detail?.instance.name ?? selectedName }}</h1>
            <div v-if="detail" class="truncate font-mono text-xs text-muted">
              MC {{ detail.instance.minecraft_version }} · {{ detail.instance.loader }}
              {{ detail.instance.loader_version ?? '' }}
            </div>
          </div>
        </div>

        <div class="flex shrink-0 items-center gap-2">
          <button
            v-if="detail"
            class="btn-secondary text-xs"
            @click="openInstanceFolder()"
          >
            <FolderOpen class="h-3.5 w-3.5 text-ochre-600" />
            {{ tr('打开目录', 'Open Folder') }}
          </button>
          <button
            v-if="detail && isDetailRunning"
            class="btn-danger text-xs"
            :disabled="stoppingGame"
            @click="stopRunningGame"
          >
            <Square class="h-3.5 w-3.5 fill-current" />
            {{ stoppingGame ? tr('正在停止...', 'Stopping...') : tr('停止游戏', 'Stop Game') }}
          </button>
          <button
            v-else-if="detail"
            class="btn-primary text-xs"
            :disabled="appStore.runningGame.running || appStore.runningGame.launching"
            @click="launchInstance(detail.instance.name)"
          >
            <Play class="h-3.5 w-3.5 fill-current" />
            {{ tr('启动游戏', 'Launch') }}
          </button>
        </div>
      </div>

      <!-- Detail Segmented Tabs (4 clean, non-overlapping tabs) -->
      <div class="card-subtle inline-flex w-fit shrink-0 flex-wrap p-1">
        <button
          v-for="tab in [
            { id: 'overview', label: tr('概览与设置', 'Overview & Folders') },
            { id: 'manage', label: tr(`本地管理 (${detail?.content.mods_total ?? 0})`, `Local Content (${detail?.content.mods_total ?? 0})`) },
            { id: 'download', label: tr('在线下载', 'Download') },
            { id: 'logs', label: tr(`实时日志 (${appStore.logs.length})`, `Live Logs (${appStore.logs.length})`) },
          ]"
          :key="tab.id"
          class="rounded-lg px-3.5 py-1.5 text-xs font-medium transition"
          :class="
            detailTab === tab.id
              ? 'pigment-pill-active shadow-sm'
              : 'text-muted hover:text-[color:var(--text-primary)]'
          "
          @click="detailTab = tab.id as InstanceDetailTab"
        >
          {{ tab.label }}
        </button>
      </div>

      <div v-if="detailLoading || !detail" class="flex flex-1 items-center justify-center">
        <Loader2 class="h-6 w-6 animate-spin text-iris-400" />
      </div>

      <!-- TAB 1: Overview, Folders & Logically Grouped Official Instance Settings -->
      <div v-else-if="detailTab === 'overview'" class="scroll-stage min-h-0 flex-1 space-y-4 overflow-y-auto pr-1 pb-8">
        <!-- Sticky Save Bar for Instance Configuration -->
        <div class="card flex flex-wrap items-center justify-between gap-3 px-4 py-3">
          <div class="min-w-0">
            <div class="text-sm font-semibold">{{ tr('实例设置与官方启动参数 (instance.toml)', 'Instance Settings & Official Launch Options') }}</div>
            <div class="text-xs text-muted">
              {{ tr('按「图形与渲染 · Java 运行环境 · 游戏启动与网络 · 实例目录」分类整理，修改后点击右侧统一保存', 'Organized into Graphics & Renderer, Java Runtime, Gameplay & Network, and Folders') }}
            </div>
          </div>
          <button class="btn-primary py-1.5 text-xs" :disabled="savingSettings" @click="saveSettings">
            {{ savingSettings ? tr('保存中...', 'Saving...') : tr('保存全部设置', 'Save All Settings') }}
          </button>
        </div>

        <div class="grid grid-cols-1 gap-4 lg:grid-cols-3">
          <div class="space-y-4 lg:col-span-2">
            <!-- GROUP 1: Graphics, Renderer (Vulkan/OpenGL), Display & Native Libraries -->
            <section class="card space-y-4 p-5">
              <div class="flex flex-wrap items-center justify-between gap-2">
                <div>
                  <h2 class="flex items-center gap-2 text-sm font-semibold">
                    <Monitor class="h-4 w-4 pigment-text" />
                    {{ tr('图形与显示 · 渲染器、窗口与原生图形库', 'Graphics & Display · Renderer, Window & Native Libs') }}
                  </h2>
                  <p class="mt-0.5 text-xs text-muted">
                    {{ tr('管理渲染后端（Vulkan / OpenGL）、窗口与全屏分辨率，以及 LWJGL / OpenAL 原生库覆盖', 'Configure graphics API (Vulkan / OpenGL), window/fullscreen resolution, and LWJGL/OpenAL native libraries') }}
                  </p>
                </div>
              </div>

              <!-- Official Minecraft 26.4+ Graphics Backend (Vulkan vs OpenGL) -->
              <div class="card-subtle space-y-2.5 p-3.5">
                <div class="flex flex-wrap items-center justify-between gap-2">
                  <div>
                    <div class="text-xs font-semibold">
                      {{ tr('渲染器 / 图形后端 (Graphics API)', 'Renderer / Graphics Backend') }}
                    </div>
                    <div class="text-[11px] text-muted">
                      {{
                        supportsGraphicsBackend
                          ? tr('Minecraft 26.4+ 官方支持 Vulkan 与 OpenGL（同步传入 --graphicsBackend 并写入 options.txt）', 'Minecraft 26.4+ official Vulkan & OpenGL selector (--graphicsBackend & options.txt)')
                          : tr('当前实例版本早于 MC 26.4，游戏仅使用 OpenGL 渲染；26.4+ 实例支持自由切换 Vulkan / OpenGL', 'Pre-26.4 Minecraft uses OpenGL only; MC 26.4+ instances support Vulkan / OpenGL switching')
                      }}
                    </div>
                  </div>
                  <div class="inline-flex rounded-xl border border-[color:var(--glass-border-outer)] bg-white/75 p-0.5">
                    <button
                      v-for="opt in [
                        { id: 'default', label: tr('默认自动', 'Default') },
                        { id: 'vulkan', label: 'Vulkan' },
                        { id: 'opengl', label: 'OpenGL' },
                      ]"
                      :key="opt.id"
                      type="button"
                      class="rounded-lg px-3 py-1 text-xs font-semibold transition"
                      :class="
                        graphicsBackend === opt.id
                          ? 'pigment-pill-active shadow-sm'
                          : 'text-muted hover:text-[color:var(--text-primary)]'
                      "
                      :disabled="!supportsGraphicsBackend && opt.id !== 'default'"
                      @click="graphicsBackend = opt.id as 'default' | 'vulkan' | 'opengl'"
                    >
                      {{ opt.label }}
                    </button>
                  </div>
                </div>

                <div v-if="supportsGraphicsBackend" class="flex flex-wrap items-center gap-4 border-t border-[color:var(--glass-border-outer)] pt-2.5 text-xs">
                  <label class="flex cursor-pointer items-center gap-2 text-muted">
                    <input v-model="vulkanValidation" type="checkbox" class="accent-[color:var(--pigment-primary)]" />
                    {{ tr('Vulkan 校验层 (--vulkanValidation)', 'Vulkan Validation (--vulkanValidation)') }}
                  </label>
                  <label class="flex cursor-pointer items-center gap-2 text-muted">
                    <input v-model="renderDebugLabels" type="checkbox" class="accent-[color:var(--pigment-primary)]" />
                    {{ tr('GPU 渲染调试标签 (--renderDebugLabels)', 'Render Debug Labels (--renderDebugLabels)') }}
                  </label>
                </div>
              </div>

              <!-- Window & Fullscreen Resolution -->
              <div class="grid grid-cols-1 gap-3 sm:grid-cols-3">
                <div>
                  <label class="mb-1 block text-xs text-muted">{{ tr('窗口宽度 (--width)', 'Window Width (--width)') }}</label>
                  <input v-model="winW" type="number" class="input-base font-mono text-xs" placeholder="854" />
                </div>
                <div>
                  <label class="mb-1 block text-xs text-muted">{{ tr('窗口高度 (--height)', 'Window Height (--height)') }}</label>
                  <input v-model="winH" type="number" class="input-base font-mono text-xs" placeholder="480" />
                </div>
                <div>
                  <label class="mb-1 block text-xs text-muted">{{ tr('全屏启动 (--fullscreen)', 'Fullscreen (--fullscreen)') }}</label>
                  <select v-model="fullscreen" class="input-base text-xs">
                    <option value="inherit">{{ tr('继承全局', 'Inherit') }}</option>
                    <option value="true">{{ tr('开启全屏', 'On') }}</option>
                    <option value="false">{{ tr('窗口模式', 'Off') }}</option>
                  </select>
                </div>
                <div>
                  <label class="mb-1 block text-xs text-muted">{{ tr('全屏宽度 (--fullscreenWidth)', 'Fullscreen Width (optional)') }}</label>
                  <input v-model="fsW" type="number" class="input-base font-mono text-xs" :placeholder="tr('留空自动', 'Auto')" />
                </div>
                <div>
                  <label class="mb-1 block text-xs text-muted">{{ tr('全屏高度 (--fullscreenHeight)', 'Fullscreen Height (optional)') }}</label>
                  <input v-model="fsH" type="number" class="input-base font-mono text-xs" :placeholder="tr('留空自动', 'Auto')" />
                </div>
              </div>

              <!-- LWJGL & OpenAL Native Libraries (right alongside Renderer & Display!) -->
              <div class="border-t border-[color:var(--border-subtle)] pt-3.5">
                <button
                  type="button"
                  class="flex w-full items-center justify-between text-xs font-semibold text-muted hover:text-[color:var(--text-primary)]"
                  @click="showAdvanced = !showAdvanced"
                >
                  <span>{{ tr('原生图形/音频库覆盖：LWJGL（Vulkan/OpenGL 绑定）与 OpenAL', 'Native Graphics & Audio Libraries: LWJGL & OpenAL Overrides') }}</span>
                  <ChevronUp v-if="showAdvanced" class="h-4 w-4" />
                  <ChevronDown v-else class="h-4 w-4" />
                </button>

                <div v-if="showAdvanced" class="mt-3 grid grid-cols-1 gap-3 sm:grid-cols-2">
                  <div class="card-subtle space-y-2 p-3">
                    <div class="text-xs font-semibold">LWJGL Native Library</div>
                    <select v-model="lwjglMode" class="input-base text-xs">
                      <option value="inherit">{{ tr('继承全局', 'Inherit') }}</option>
                      <option value="bundled">bundled</option>
                      <option value="system">system</option>
                      <option value="custom">custom</option>
                    </select>
                    <div v-if="lwjglMode === 'custom'" class="flex gap-1.5">
                      <input v-model="lwjglPath" class="input-base font-mono text-xs" placeholder="/path/to/lwjgl" />
                      <button class="btn-secondary px-2" @click="pickCustomPath('lwjgl')">
                        <FolderOpen class="h-3.5 w-3.5" />
                      </button>
                    </div>
                    <div v-if="detail.detected_system_lwjgl" class="truncate font-mono text-[10px] text-faint">
                      {{ tr('本机探测', 'Detected') }}: {{ detail.detected_system_lwjgl }}
                    </div>
                  </div>

                  <div class="card-subtle space-y-2 p-3">
                    <div class="text-xs font-semibold">OpenAL Native Library</div>
                    <select v-model="openalMode" class="input-base text-xs">
                      <option value="inherit">{{ tr('继承全局', 'Inherit') }}</option>
                      <option value="bundled">bundled</option>
                      <option value="system">system</option>
                      <option value="custom">custom</option>
                    </select>
                    <div v-if="openalMode === 'custom'" class="flex gap-1.5">
                      <input v-model="openalPath" class="input-base font-mono text-xs" placeholder="/path/to/libopenal" />
                      <button class="btn-secondary px-2" @click="pickCustomPath('openal')">
                        <FolderOpen class="h-3.5 w-3.5" />
                      </button>
                    </div>
                    <div v-if="detail.detected_system_openal" class="truncate font-mono text-[10px] text-faint">
                      {{ tr('本机探测', 'Detected') }}: {{ detail.detected_system_openal }}
                    </div>
                  </div>
                </div>
              </div>
            </section>

            <!-- GROUP 2: Java, Memory & JVM Runtime -->
            <section class="card space-y-4 p-5">
              <div>
                <h2 class="flex items-center gap-2 text-sm font-semibold">
                  <Cpu class="h-4 w-4 pigment-text" />
                  {{ tr('Java 与运行环境 · 内存分配与 JVM 参数', 'Java & Runtime · Memory & JVM Args') }}
                </h2>
                <p class="mt-0.5 text-xs text-muted">
                  {{ tr('控制堆内存上下限、Java 版本/路径、额外 JVM 参数与官方 JFR 性能采样', 'Manage heap memory, Java selection, JVM flags, and official JFR profiling') }}
                </p>
              </div>

              <div>
                <div class="mb-2 flex items-center justify-between text-xs">
                  <span class="text-muted">{{ tr('最大分配内存 (-Xmx)', 'Max Memory (-Xmx)') }}</span>
                  <span class="pigment-text font-mono font-bold tabular-nums">{{ maxMem }} MiB</span>
                </div>
                <input
                  v-model.number="maxMem"
                  type="range"
                  min="512"
                  max="16384"
                  step="256"
                  class="iris-range w-full"
                />
              </div>

              <div class="grid grid-cols-1 gap-3 sm:grid-cols-3">
                <div>
                  <label class="mb-1 block text-xs text-muted">{{ tr('最小内存 (-Xms MiB)', 'Min Memory (-Xms MiB)') }}</label>
                  <input v-model.number="minMem" type="number" min="256" step="256" class="input-base font-mono text-xs" />
                </div>
                <div>
                  <label class="mb-1 block text-xs text-muted">{{ tr('Java 选择 (auto / 版本 / 路径)', 'Java (auto / major / path)') }}</label>
                  <div class="flex gap-1.5">
                    <input v-model="javaSel" class="input-base font-mono text-xs" />
                    <button class="btn-secondary shrink-0 px-2.5" @click="pickCustomPath('java')">
                      <FolderOpen class="h-3.5 w-3.5 text-ochre-500" />
                    </button>
                  </div>
                </div>
                <div>
                  <label class="mb-1 block text-xs text-muted">{{ tr('缺失时自动下载 Java', 'Auto-Download Java') }}</label>
                  <select v-model="javaAutoDl" class="input-base text-xs">
                    <option value="inherit">{{ tr('继承全局', 'Inherit') }}</option>
                    <option value="true">{{ tr('自动下载', 'Enabled') }}</option>
                    <option value="false">{{ tr('启动前询问', 'Ask First') }}</option>
                  </select>
                </div>
              </div>

              <div class="grid grid-cols-1 gap-3 sm:grid-cols-3 sm:items-end">
                <div class="sm:col-span-2">
                  <label class="mb-1 block text-xs text-muted">{{ tr('额外 JVM 参数（空格分隔，如 GC 优化参数）', 'Extra JVM Args (space-separated)') }}</label>
                  <input v-model="extraJvm" class="input-base font-mono text-xs" placeholder="-XX:+UseG1GC" />
                </div>
                <label class="flex cursor-pointer items-center gap-2 pb-2 text-xs text-muted">
                  <input v-model="jfrProfile" type="checkbox" class="accent-[color:var(--pigment-primary)]" />
                  {{ tr('启用 JFR 采样 (--jfrProfile)', 'JFR Profile (--jfrProfile)') }}
                </label>
              </div>
            </section>

            <!-- GROUP 3: Gameplay, Quick Play, Official Client Flags & Proxy -->
            <section class="card space-y-4 p-5">
              <div>
                <h2 class="flex items-center gap-2 text-sm font-semibold">
                  <Gamepad2 class="h-4 w-4 pigment-text" />
                  {{ tr('游戏启动与网络 · Quick Play、官方客户端参数与代理', 'Gameplay & Network · Quick Play, Client Flags & Proxy') }}
                </h2>
                <p class="mt-0.5 text-xs text-muted">
                  {{ tr('配置启动直连存档/服务器、官方客户端模式开关、SOCKS 代理及自定义游戏参数', 'Configure Quick Play auto-join, official Minecraft client mode flags, SOCKS proxy, and extra game args') }}
                </p>
              </div>

              <!-- Quick Play -->
              <div class="card-subtle space-y-2 p-3.5">
                <div class="text-xs font-semibold">
                  {{ tr('快速游玩 Quick Play（以下前三项最多填一项，启动直连）', 'Quick Play (fill at most one target)') }}
                </div>
                <div class="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                  <input v-model="qpWorld" class="input-base text-xs" :placeholder="tr('直连存档名 (--quickPlaySingleplayer)', 'World folder (--quickPlaySingleplayer)')" />
                  <input v-model="qpServer" class="input-base font-mono text-xs" :placeholder="tr('服务器地址:端口 (--quickPlayMultiplayer)', 'host:port (--quickPlayMultiplayer)')" />
                  <input v-model="qpRealms" class="input-base font-mono text-xs" :placeholder="tr('Realms ID (--quickPlayRealms)', 'Realms ID (--quickPlayRealms)')" />
                  <input v-model="qpLog" class="input-base font-mono text-xs" :placeholder="tr('Quick Play 日志相对路径 (可选)', 'Quick Play log path (optional)')" />
                </div>
              </div>

              <!-- Official Client Mode Flags -->
              <div class="flex flex-wrap items-center gap-4 text-xs">
                <label class="flex cursor-pointer items-center gap-2 text-muted">
                  <input v-model="disableMultiplayer" type="checkbox" class="accent-[color:var(--pigment-primary)]" />
                  {{ tr('禁用多人游戏 (--disableMultiplayer)', 'Disable Multiplayer (--disableMultiplayer)') }}
                </label>
                <label class="flex cursor-pointer items-center gap-2 text-muted">
                  <input v-model="disableChat" type="checkbox" class="accent-[color:var(--pigment-primary)]" />
                  {{ tr('禁用聊天 (--disableChat)', 'Disable Chat (--disableChat)') }}
                </label>
                <label class="flex cursor-pointer items-center gap-2 text-muted">
                  <input v-model="demoMode" type="checkbox" class="accent-[color:var(--pigment-primary)]" />
                  {{ tr('演示模式 (--demo)', 'Demo Mode (--demo)') }}
                </label>
              </div>

              <!-- Official Game SOCKS Proxy & Extra Game Args -->
              <div class="grid grid-cols-1 gap-3 sm:grid-cols-3">
                <div>
                  <label class="mb-1 block text-xs text-muted">{{ tr('SOCKS 代理主机 (--proxyHost)', 'SOCKS Proxy Host (--proxyHost)') }}</label>
                  <input v-model="proxyHost" class="input-base font-mono text-xs" placeholder="127.0.0.1" />
                </div>
                <div>
                  <label class="mb-1 block text-xs text-muted">{{ tr('代理端口 (--proxyPort)', 'Proxy Port (--proxyPort)') }}</label>
                  <input v-model="proxyPort" type="number" min="1" max="65535" class="input-base font-mono text-xs" placeholder="1080" />
                </div>
                <div>
                  <label class="mb-1 block text-xs text-muted">{{ tr('额外游戏参数（空格分隔）', 'Extra Game Args') }}</label>
                  <input v-model="extraGameArgs" class="input-base font-mono text-xs" placeholder="--tracy" />
                </div>
              </div>
            </section>

            <!-- GROUP 4: Instance Folders & Version Isolation (kept right next to game_dir!) -->
            <section class="card space-y-3 p-5">
              <div class="flex flex-wrap items-center justify-between gap-2">
                <div>
                  <h2 class="flex items-center gap-2 text-sm font-semibold">
                    <FolderOpen class="h-4 w-4 pigment-text" />
                    {{ tr('实例文件夹与版本隔离', 'Instance Folders & Isolation') }}
                  </h2>
                  <p class="mt-0.5 text-xs text-muted">
                    {{ tr('管理当前实例的隔离开关与游戏运行目录，一键直达 mods、saves、材质包、光影包与截图', 'Control version isolation, customize game directory, and open mods, saves, packs, or screenshots') }}
                  </p>
                </div>
                <div class="flex flex-wrap items-center gap-2">
                  <button class="btn-primary py-1.5 text-xs" @click="openInstanceFolder()">
                    <FolderOpen class="h-3.5 w-3.5" />
                    {{ tr('打开游戏目录', 'Open Game Folder') }}
                  </button>
                  <button class="btn-secondary py-1.5 text-xs" @click="pickCustomGameDir">
                    {{ tr('修改游戏目录', 'Change Folder') }}
                  </button>
                  <button
                    v-if="detail.instance_config?.game_dir"
                    class="btn-secondary py-1.5 text-xs"
                    @click="resetCustomGameDir"
                  >
                    <RotateCcw class="h-3.5 w-3.5" />
                    {{ tr('恢复默认', 'Reset') }}
                  </button>
                </div>
              </div>

              <label class="flex cursor-pointer items-center gap-2 text-xs text-muted">
                <input v-model="isolated" type="checkbox" class="accent-[color:var(--pigment-primary)]" />
                {{ tr('启用独立版本隔离目录（未指定自定义 game_dir 时，存档与模组独立存放在该实例文件夹内）', 'Isolate game directory inside this instance folder') }}
              </label>

              <div class="grid grid-cols-1 gap-2.5 md:grid-cols-2">
                <div class="card-subtle flex items-center justify-between gap-2 px-3.5 py-2.5">
                  <div class="min-w-0">
                    <div class="flex items-center gap-1.5 text-xs font-semibold">
                      <span>{{ tr('当前游戏目录 (game_dir)', 'Active Game Folder') }}</span>
                      <span v-if="detail.instance_config?.game_dir" class="pigment-accent-pill rounded px-1.5 py-0.5 text-[10px]">
                        {{ tr('自定义', 'Custom') }}
                      </span>
                    </div>
                    <div class="truncate font-mono text-[11px] text-faint select-text" :title="detail.game_dir">
                      {{ detail.game_dir }}
                    </div>
                  </div>
                  <button class="btn-secondary shrink-0 px-2.5 py-1 text-xs" @click="openInstanceFolder()">
                    <FolderOpen class="h-3.5 w-3.5 pigment-accent-text" />
                  </button>
                </div>

                <div class="card-subtle flex items-center justify-between gap-2 px-3.5 py-2.5">
                  <div class="min-w-0">
                    <div class="text-xs font-semibold">{{ tr('实例元数据目录 (version.json)', 'Instance Metadata Folder') }}</div>
                    <div class="truncate font-mono text-[11px] text-faint select-text" :title="detail.instance_dir">
                      {{ detail.instance_dir }}
                    </div>
                  </div>
                  <button class="btn-secondary shrink-0 px-2.5 py-1 text-xs" @click="api.openPath(detail.instance_dir, true)">
                    <FolderOpen class="h-3.5 w-3.5 pigment-text" />
                  </button>
                </div>
              </div>

              <div class="flex flex-wrap gap-2 pt-0.5">
                <button
                  v-for="sub in [
                    { id: 'mods', label: tr('模组 (mods)', 'mods') },
                    { id: 'saves', label: tr('世界存档 (saves)', 'saves') },
                    { id: 'resourcepacks', label: tr('材质包 (resourcepacks)', 'resourcepacks') },
                    { id: 'shaderpacks', label: tr('光影包 (shaderpacks)', 'shaderpacks') },
                    { id: 'screenshots', label: tr('游戏截图 (screenshots)', 'screenshots') },
                    { id: 'config', label: tr('模组配置 (config)', 'config') },
                    { id: 'logs', label: tr('游戏日志 (logs)', 'logs') },
                  ]"
                  :key="sub.id"
                  type="button"
                  class="btn-secondary !px-3 !py-1.5 text-xs"
                  @click="openInstanceFolder(sub.id)"
                >
                  <FolderOpen class="h-3.5 w-3.5 pigment-accent-text" />
                  {{ sub.label }}
                </button>
              </div>
            </section>
          </div>

          <!-- Right Actions Column -->
          <div class="space-y-4">
            <div class="card space-y-3 p-4">
              <div class="flex items-center gap-2 text-sm font-semibold">
                <ArrowUpCircle class="h-4 w-4 text-sage-500 dark:text-sage-300" />
                {{ tr('加载器版本升级', 'Loader Upgrade') }}
              </div>
              <div class="font-mono text-xs text-muted">
                {{ detail.instance.loader }} {{ detail.instance.loader_version ?? tr('（原版）', '(Vanilla)') }}
              </div>
              <div
                v-if="upgradeCheck && !upgradeCheck.up_to_date"
                class="rounded-xl border border-sage-400/35 bg-sage-500/12 p-2.5 text-xs text-sage-700 dark:text-sage-200"
              >
                {{ tr('可用新版本：', 'Update available: ') }}
                <span class="font-mono font-bold">{{ upgradeCheck.target_version }}</span>
              </div>
              <div class="flex flex-wrap gap-2">
                <button
                  class="btn-secondary text-xs"
                  :disabled="upgrading || detail.instance.loader === 'vanilla'"
                  @click="checkUpgrade"
                >
                  {{ tr('检查更新', 'Check') }}
                </button>
                <button
                  v-if="upgradeCheck && !upgradeCheck.up_to_date"
                  class="btn-primary text-xs"
                  :disabled="upgrading"
                  @click="applyUpgrade"
                >
                  {{ tr('立即升级', 'Upgrade Now') }}
                </button>
              </div>
            </div>

            <div class="card space-y-3 p-4">
              <div class="flex items-center gap-2 text-sm font-semibold">
                <Package class="h-4 w-4 text-iris-500 dark:text-iris-300" />
                {{ tr('导出 Modrinth 整合包', 'Export .mrpack') }}
              </div>
              <div class="space-y-1.5 text-xs text-muted">
                <label class="flex cursor-pointer items-center gap-2">
                  <input v-model="exportIncludeLocal" type="checkbox" class="accent-iris-500" />
                  {{ tr('包含本地无源 Mod 与配置', 'Include local mods & config') }}
                </label>
                <label class="flex cursor-pointer items-center gap-2">
                  <input v-model="exportIncludeSaves" type="checkbox" class="accent-iris-500" />
                  {{ tr('包含世界存档 (saves/)', 'Include world saves') }}
                </label>
              </div>
              <button class="btn-secondary w-full text-xs" :disabled="exportingPack" @click="exportPack">
                <Upload class="h-3.5 w-3.5" />
                {{ exportingPack ? tr('打包中...', 'Exporting...') : tr('导出 .mrpack', 'Export .mrpack') }}
              </button>
            </div>
          </div>
        </div>
      </div>

      <!-- TAB 2: Pure Local Content Management (Mods / Worlds / Servers / Resource Packs / Shaders — NO online browser here!) -->
      <div v-else-if="detailTab === 'manage'" class="scroll-stage min-h-0 flex-1 space-y-4 overflow-y-auto pr-1 pb-8">
        <div class="card flex shrink-0 flex-wrap items-center justify-between gap-3 px-4 py-3">
          <div class="card-subtle inline-flex flex-wrap p-1">
            <button
              v-for="sub in [
                { id: 'mods', icon: Layers, label: tr(`模组 (${detail?.content.mods_total ?? mods.length})`, `Mods (${detail?.content.mods_total ?? mods.length})`) },
                { id: 'worlds', icon: Globe, label: tr(`世界存档 (${detail?.content.worlds ?? worlds.length})`, `Worlds (${detail?.content.worlds ?? worlds.length})`) },
                { id: 'servers', icon: Server, label: tr(`服务器 (${detail?.content.servers ?? servers.length})`, `Servers (${detail?.content.servers ?? servers.length})`) },
                { id: 'resourcepack', icon: Image, label: tr(`材质包 (${detail?.content.resource_packs ?? 0})`, `Resource Packs (${detail?.content.resource_packs ?? 0})`) },
                { id: 'shader', icon: Sparkles, label: tr(`光影包 (${detail?.content.shader_packs ?? 0})`, `Shaders (${detail?.content.shader_packs ?? 0})`) },
              ]"
              :key="sub.id"
              type="button"
              class="inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition"
              :class="
                manageSub === sub.id
                  ? 'pigment-pill-active shadow-sm'
                  : 'text-muted hover:text-[color:var(--text-primary)]'
              "
              @click="manageSub = sub.id as 'mods' | 'worlds' | 'servers' | 'resourcepack' | 'shader'"
            >
              <component :is="sub.icon" class="h-3.5 w-3.5" />
              {{ sub.label }}
            </button>
          </div>

          <div class="flex flex-wrap items-center gap-2">
            <template v-if="manageSub === 'mods'">
              <button class="btn-secondary text-xs" @click="openInstanceFolder('mods')">
                <FolderOpen class="h-3.5 w-3.5 pigment-accent-text" />
                {{ tr('打开 mods', 'Open mods') }}
              </button>
              <button class="btn-secondary text-xs" :disabled="modBusy" @click="addLocalJar">
                <Plus class="h-3.5 w-3.5 text-sage-600" />
                {{ tr('添加本地 .jar', 'Add .jar') }}
              </button>
              <button class="btn-secondary text-xs" :disabled="modBusy" @click="checkOrUpdateMods(true)">
                {{ tr('检查更新', 'Check') }}
              </button>
              <button class="btn-secondary text-xs" :disabled="modBusy" @click="checkOrUpdateMods(false)">
                <Download class="h-3.5 w-3.5 pigment-text" />
                {{ tr('一键更新', 'Update All') }}
              </button>
            </template>
            <template v-else-if="manageSub === 'worlds'">
              <button class="btn-secondary text-xs" @click="openInstanceFolder('saves')">
                <FolderOpen class="h-3.5 w-3.5 pigment-accent-text" />
                {{ tr('打开 saves 文件夹', 'Open saves/') }}
              </button>
            </template>
            <template v-else-if="manageSub === 'resourcepack' || manageSub === 'shader'">
              <button
                class="btn-secondary text-xs"
                @click="openInstanceFolder(manageSub === 'resourcepack' ? 'resourcepacks' : 'shaderpacks')"
              >
                <FolderOpen class="h-3.5 w-3.5 pigment-accent-text" />
                {{ tr('打开文件夹', 'Open Folder') }}
              </button>
              <button class="btn-secondary text-xs" :disabled="packBusy" @click="addLocalPack">
                <Plus class="h-3.5 w-3.5 text-sage-600" />
                {{ tr('导入本地 .zip', 'Import .zip') }}
              </button>
            </template>
          </div>
        </div>

        <!-- LOCAL SUB 1: Installed Mods + Pending CurseForge -->
        <template v-if="manageSub === 'mods'">
          <div
            v-if="pendingMods.length > 0"
            class="card border-ochre-500/45 bg-ochre-100/75 p-4"
          >
            <div class="flex flex-wrap items-center justify-between gap-2">
              <div>
                <div class="text-sm font-semibold text-ochre-600">
                  {{ tr(`有 ${pendingMods.length} 个受限 CurseForge 模组待手动补全`, `${pendingMods.length} Restricted CurseForge Mod(s) Pending`) }}
                </div>
                <div class="text-xs text-muted">
                  {{ tr('点击打开下载页保存至浏览器“下载”目录后，点击「自动扫描导入」即可一键补全。', 'Download from browser into Downloads folder, then click Scan & Import.') }}
                </div>
              </div>
              <button class="btn-primary text-xs" :disabled="modBusy" @click="syncPendingMods">
                <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': modBusy }" />
                {{ tr('自动扫描下载目录并导入', 'Scan Downloads & Import') }}
              </button>
            </div>
            <div class="mt-3 grid max-h-36 grid-cols-[repeat(auto-fill,minmax(220px,1fr))] gap-1.5 overflow-y-auto">
              <div
                v-for="pm in pendingMods"
                :key="`${pm.project_id}-${pm.file_id}`"
                class="card-subtle flex items-center justify-between px-3 py-1.5 text-xs"
              >
                <span class="truncate font-medium">{{ pm.name }}</span>
                <button
                  class="pigment-text inline-flex shrink-0 items-center gap-1 text-[11px] font-semibold hover:underline"
                  @click="api.openPath(pm.download_page_url)"
                >
                  <ExternalLink class="h-3 w-3" />
                  {{ tr('下载页', 'Open') }}
                </button>
              </div>
            </div>
          </div>

          <div class="card divide-y divide-[color:var(--border-subtle)] overflow-hidden">
            <div v-if="modsLoading" class="flex justify-center p-6">
              <Loader2 class="h-5 w-5 animate-spin pigment-text" />
            </div>
            <div
              v-for="mod in mods"
              :key="mod.filename"
              class="flex items-center justify-between gap-3 px-4 py-3"
            >
              <div class="flex min-w-0 items-center gap-3">
                <button
                  type="button"
                  class="mc-switch relative inline-flex h-5 w-9 shrink-0 items-center rounded-full transition"
                  :class="mod.enabled ? 'bg-sage-500' : 'bg-black/25'"
                  @click="toggleMod(mod)"
                >
                  <span
                    class="mc-switch-knob inline-block h-3.5 w-3.5 transform rounded-full transition"
                    :class="mod.enabled ? 'translate-x-4' : 'translate-x-1'"
                  />
                </button>

                <div class="min-w-0">
                  <div class="flex flex-wrap items-center gap-2">
                    <span class="truncate text-sm font-medium" :class="{ 'line-through opacity-50': !mod.enabled }">
                      {{ mod.name }}
                    </span>
                    <span
                      class="rounded-md px-1.5 py-0.5 font-mono text-[10px] font-semibold"
                      :class="mod.source === 'modrinth' ? 'pigment-secondary-pill' : 'pigment-accent-pill'"
                    >
                      {{ mod.source }}
                    </span>
                    <span v-if="mod.version_number" class="font-mono text-[11px] text-faint">
                      {{ mod.version_number }}
                    </span>
                  </div>
                  <div class="truncate font-mono text-[11px] text-muted">{{ mod.filename }}</div>
                </div>
              </div>

              <button
                class="rounded-lg p-1.5 text-faint transition hover:bg-clay-500/15 hover:text-clay-600"
                @click="removeMod(mod)"
              >
                <Trash2 class="h-4 w-4" />
              </button>
            </div>
            <div v-if="!modsLoading && mods.length === 0" class="flex flex-col items-center gap-3 p-8 text-center text-xs text-muted">
              <span>{{ tr('该实例暂无本地已安装模组，可拖入 .jar 或前往「在线下载」挑选安装。', 'No local mods installed yet. Drop .jar files or open Online Download.') }}</span>
              <button class="btn-primary text-xs" @click="downloadKind = 'mod'; detailTab = 'download'">
                <Download class="h-3.5 w-3.5" />
                {{ tr('前往在线下载模组', 'Go to Online Download') }}
              </button>
            </div>
          </div>
        </template>

        <!-- LOCAL SUB 2: Worlds -->
        <div v-else-if="manageSub === 'worlds'" class="card divide-y divide-[color:var(--border-subtle)] overflow-hidden">
          <div
            v-for="w in worlds"
            :key="w.folder"
            class="flex items-center justify-between gap-3 px-4 py-3"
          >
            <div class="min-w-0">
              <div class="flex items-center gap-2">
                <span class="truncate text-sm font-semibold">{{ w.name }}</span>
                <span v-if="w.game_mode" class="rounded-md bg-sage-500/14 px-2 py-0.5 text-[10px] capitalize text-sage-600 dark:text-sage-300">
                  {{ w.hardcore ? 'Hardcore' : w.game_mode }}
                </span>
                <span v-if="w.mc_version" class="font-mono text-[11px] text-faint">{{ w.mc_version }}</span>
              </div>
              <div class="font-mono text-[11px] text-muted">
                {{ w.folder }} · {{ formatBytes(w.size_bytes) }} · {{ w.file_count }} files
              </div>
            </div>
            <div class="flex items-center gap-2">
              <button class="btn-secondary text-xs" @click="exportWorld(w)">
                <HardDrive class="h-3.5 w-3.5 pigment-text" />
                {{ tr('备份 .zip', 'Backup .zip') }}
              </button>
              <button class="btn-danger px-2.5 py-1.5 text-xs" @click="removeWorld(w)">
                <Trash2 class="h-3.5 w-3.5" />
              </button>
            </div>
          </div>
          <div v-if="worlds.length === 0" class="p-8 text-center text-xs text-muted">
            {{ tr('暂无世界存档', 'No worlds found in saves/') }}
          </div>
        </div>

        <!-- LOCAL SUB 3: Servers -->
        <div v-else-if="manageSub === 'servers'" class="space-y-3">
          <div class="card grid grid-cols-1 gap-2.5 p-4 sm:grid-cols-4">
            <input v-model="newServerName" class="input-base text-xs" :placeholder="tr('服务器名称', 'Server Name')" />
            <input v-model="newServerAddr" class="input-base font-mono text-xs" :placeholder="tr('地址 (如 mc.example.com)', 'Address (host:port)')" />
            <select v-model="newServerTex" class="input-base text-xs">
              <option value="prompt">{{ tr('材质包：询问', 'Textures: Prompt') }}</option>
              <option value="enabled">{{ tr('材质包：允许', 'Textures: Enabled') }}</option>
              <option value="disabled">{{ tr('材质包：禁用', 'Textures: Disabled') }}</option>
            </select>
            <button class="btn-primary text-xs" @click="addNewServer">
              <Plus class="h-3.5 w-3.5" />
              {{ tr('添加服务器', 'Add Server') }}
            </button>
          </div>

          <div class="card divide-y divide-[color:var(--border-subtle)] overflow-hidden">
            <div
              v-for="s in servers"
              :key="`${s.index}-${s.ip}`"
              class="flex items-center justify-between gap-3 px-4 py-3"
            >
              <div>
                <div class="text-sm font-semibold">{{ s.name }}</div>
                <div class="font-mono text-xs text-muted">{{ s.ip }}</div>
              </div>
              <button class="btn-danger px-2.5 py-1.5 text-xs" @click="removeServer(s)">
                <Trash2 class="h-3.5 w-3.5" />
              </button>
            </div>
            <div v-if="servers.length === 0" class="p-8 text-center text-xs text-muted">
              {{ tr('servers.dat 中暂无服务器条目', 'No servers saved in servers.dat') }}
            </div>
          </div>
        </div>

        <!-- LOCAL SUB 4 & 5: Installed Resource Packs & Shaders -->
        <div v-else class="card divide-y divide-[color:var(--border-subtle)] overflow-hidden">
          <div
            v-for="p in packs"
            :key="p.filename"
            class="flex items-center justify-between gap-3 px-4 py-3"
          >
            <div class="flex min-w-0 items-center gap-3">
              <button
                type="button"
                class="mc-switch relative inline-flex h-5 w-9 shrink-0 items-center rounded-full transition"
                :class="p.enabled ? 'bg-sage-500' : 'bg-black/30'"
                @click="togglePack(p)"
              >
                <span
                  class="mc-switch-knob inline-block h-3.5 w-3.5 transform rounded-full transition"
                  :class="p.enabled ? 'translate-x-4' : 'translate-x-1'"
                />
              </button>
              <div class="min-w-0">
                <div class="truncate text-sm font-medium" :class="{ 'line-through opacity-50': !p.enabled }">
                  {{ p.name }}
                </div>
                <div class="font-mono text-[11px] text-muted">
                  {{ p.filename }} · {{ formatBytes(p.size_bytes) }}
                </div>
              </div>
            </div>
            <button class="rounded-lg p-1.5 text-faint hover:bg-clay-500/15 hover:text-clay-500" @click="removePack(p)">
              <Trash2 class="h-4 w-4" />
            </button>
          </div>
          <div v-if="packs.length === 0" class="flex flex-col items-center gap-3 p-8 text-center text-xs text-muted">
            <span>{{ manageSub === 'resourcepack' ? tr('暂无本地材质包', 'No local resource packs') : tr('暂无本地光影包', 'No local shader packs') }}</span>
            <button
              class="btn-primary text-xs"
              @click="downloadKind = manageSub === 'resourcepack' ? 'resourcepack' : 'shader'; detailTab = 'download'"
            >
              <Download class="h-3.5 w-3.5" />
              {{ manageSub === 'resourcepack' ? tr('前往在线下载材质包', 'Browse Resource Packs') : tr('前往在线下载光影包', 'Browse Shaders') }}
            </button>
          </div>
        </div>
      </div>

      <!-- TAB 3: Unified Online Download Hub (Mods / Resource Packs / Shaders WITH Modrinth Cover Artwork!) -->
      <div v-else-if="detailTab === 'download'" class="scroll-stage min-h-0 flex-1 space-y-4 overflow-y-auto pr-1 pb-8">
        <div class="card flex flex-col gap-3.5 p-4">
          <div class="flex flex-wrap items-center justify-between gap-3">
            <div class="card-subtle inline-flex flex-wrap p-1">
              <button
                v-for="k in [
                  { id: 'mod', icon: Layers, label: tr('模组 (Mods)', 'Mods') },
                  { id: 'resourcepack', icon: Image, label: tr('材质包', 'Resource Packs') },
                  { id: 'shader', icon: Sparkles, label: tr('光影包', 'Shaders') },
                ]"
                :key="k.id"
                type="button"
                class="inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition"
                :class="
                  downloadKind === k.id
                    ? 'pigment-pill-active shadow-sm'
                    : 'text-muted hover:text-[color:var(--text-primary)]'
                "
                @click="downloadKind = k.id as 'mod' | 'resourcepack' | 'shader'"
              >
                <component :is="k.icon" class="h-3.5 w-3.5" />
                {{ k.label }}
              </button>
            </div>

            <div class="flex flex-1 flex-wrap items-center justify-end gap-2">
              <input
                v-model="downloadQuery"
                class="input-base min-w-[200px] max-w-md flex-1 text-xs"
                :placeholder="
                  downloadKind === 'mod'
                    ? tr('留空浏览热门兼容模组，或输入关键词（如 sodium, iris）...', 'Leave empty for popular mods, or search...')
                    : downloadKind === 'resourcepack'
                      ? tr('留空浏览热门材质包，或输入关键词...', 'Leave empty for popular resource packs, or search...')
                      : tr('留空浏览热门光影包，或输入关键词...', 'Leave empty for popular shaders, or search...')
                "
                @keyup.enter="searchOnlineDownloads(0)"
              />
              <button class="btn-primary text-xs" :disabled="downloadSearching" @click="searchOnlineDownloads(0)">
                <Search class="h-3.5 w-3.5" />
                {{ downloadQuery.trim() ? tr('搜索', 'Search') : tr('刷新热门', 'Popular') }}
              </button>
              <button
                v-if="downloadQuery.trim()"
                class="btn-secondary text-xs"
                @click="downloadQuery = ''; searchOnlineDownloads(0)"
              >
                {{ tr('重置', 'Reset') }}
              </button>
            </div>
          </div>

          <div v-if="downloadSearching" class="flex items-center justify-center gap-2 py-10 text-xs text-muted">
            <Loader2 class="h-4 w-4 animate-spin pigment-text" />
            {{ tr('正在从 Modrinth 加载适配当前实例的资源与封面...', 'Loading compatible Modrinth resources...') }}
          </div>

          <template v-else-if="downloadPage">
            <div class="flex flex-wrap items-center justify-between gap-2 text-xs text-muted">
              <div class="flex flex-wrap items-center gap-2">
                <span>
                  {{
                    tr(
                      `适配 MC ${detail.instance.minecraft_version}${downloadKind === 'mod' ? ` (${detail.instance.loader})` : ''} · 共 ${downloadPage.total_hits.toLocaleString()} 项`,
                      `For MC ${detail.instance.minecraft_version}${downloadKind === 'mod' ? ` (${detail.instance.loader})` : ''} · ${downloadPage.total_hits.toLocaleString()} results`,
                    )
                  }}
                </span>
                <button
                  v-if="activeOnlineInstallCount > 0"
                  type="button"
                  class="pigment-pill inline-flex items-center gap-1 rounded-lg px-2 py-0.5 text-[11px] font-semibold transition hover:opacity-85"
                  @click="appStore.download.visible = true; appStore.download.expanded = true"
                >
                  <Loader2 class="h-3 w-3 animate-spin" />
                  {{ tr(`下载队列 ${activeOnlineInstallCount} 项（点击展开管理）`, `Queue: ${activeOnlineInstallCount} item(s) — click to manage`) }}
                </button>
              </div>
              <div class="flex items-center gap-1.5 font-mono">
                <button
                  class="btn-secondary !px-2.5 !py-1 text-xs"
                  :disabled="downloadPage.offset <= 0 || downloadSearching"
                  @click="searchOnlineDownloads(Math.max(0, downloadPage.offset - downloadPage.limit))"
                >
                  {{ tr('上一页', 'Prev') }}
                </button>
                <span class="px-1 text-[11px]">
                  {{ Math.floor(downloadPage.offset / downloadPage.limit) + 1 }} /
                  {{ Math.max(1, Math.ceil(downloadPage.total_hits / downloadPage.limit)) }}
                </span>
                <button
                  class="btn-secondary !px-2.5 !py-1 text-xs"
                  :disabled="downloadPage.offset + downloadPage.limit >= downloadPage.total_hits || downloadSearching"
                  @click="searchOnlineDownloads(downloadPage.offset + downloadPage.limit)"
                >
                  {{ tr('下一页', 'Next') }}
                </button>
              </div>
            </div>

            <div class="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-3">
              <div
                v-for="hit in downloadPage.hits"
                :key="hit.project_id"
                class="card-subtle flex flex-col justify-between gap-3 p-3.5"
              >
                <div class="flex items-start gap-3">
                  <!-- Modrinth Project Cover Artwork -->
                  <div class="mc-slot flex h-14 w-14 shrink-0 items-center justify-center overflow-hidden !rounded-xl !p-0">
                    <img
                      v-if="hit.icon_url && !brokenIcons[hit.project_id]"
                      :src="hit.icon_url"
                      :alt="hit.title"
                      loading="lazy"
                      class="h-full w-full object-cover"
                      @error="brokenIcons[hit.project_id] = true"
                    />
                    <Layers v-else-if="downloadKind === 'mod'" class="h-6 w-6 pigment-text opacity-70" />
                    <Image v-else-if="downloadKind === 'resourcepack'" class="h-6 w-6 pigment-secondary-text opacity-70" />
                    <Sparkles v-else class="h-6 w-6 pigment-accent-text opacity-70" />
                  </div>

                  <div class="min-w-0 flex-1">
                    <div class="flex items-start justify-between gap-2">
                      <div class="truncate text-xs font-semibold" :title="hit.title">{{ hit.title }}</div>
                      <span class="shrink-0 font-mono text-[10px] text-faint">
                        {{ hit.downloads.toLocaleString() }} ↓
                      </span>
                    </div>
                    <p class="mt-1 line-clamp-2 text-[11px] leading-relaxed text-muted">
                      {{ hit.description }}
                    </p>
                  </div>
                </div>

                <div class="flex items-center justify-between gap-2 border-t border-[color:var(--glass-border-outer)] pt-2">
                  <span class="truncate font-mono text-[10px] text-faint">{{ hit.slug }}</span>
                  <span
                    v-if="isOnlineItemInstalled(downloadKind, hit.slug)"
                    class="pigment-secondary-pill inline-flex shrink-0 items-center gap-1 rounded-lg px-2.5 py-1 text-[11px] font-semibold"
                  >
                    <Check class="h-3 w-3" />
                    {{ tr('已安装', 'Installed') }}
                  </span>
                  <button
                    v-else-if="getOnlineItemQueueStatus(downloadKind, hit.slug) === 'downloading'"
                    type="button"
                    class="btn-secondary shrink-0 px-2.5 py-1 text-[11px]"
                    :title="tr('点击取消当前下载', 'Click to cancel download')"
                    @click="cancelOnlineItemFromQueue(downloadKind, hit.slug)"
                  >
                    <Loader2 class="h-3 w-3 animate-spin pigment-text" />
                    {{ tr('下载中', 'Downloading') }}
                    <X class="h-3 w-3 text-clay-600" />
                  </button>
                  <button
                    v-else-if="getOnlineItemQueueStatus(downloadKind, hit.slug) === 'queued'"
                    type="button"
                    class="btn-secondary shrink-0 px-2.5 py-1 text-[11px]"
                    :title="tr('点击从下载队列移除', 'Click to remove from queue')"
                    @click="cancelOnlineItemFromQueue(downloadKind, hit.slug)"
                  >
                    <Clock class="h-3 w-3 text-ochre-600" />
                    {{ tr('排队中', 'Queued') }}
                    <X class="h-3 w-3 text-clay-600" />
                  </button>
                  <button
                    v-else
                    type="button"
                    class="btn-primary shrink-0 px-3 py-1 text-[11px]"
                    @click="installOnlineSlug(hit.slug, hit.title)"
                  >
                    <Download class="h-3 w-3" />
                    {{ tr('安装', 'Install') }}
                  </button>
                </div>
              </div>
            </div>
          </template>
        </div>
      </div>

      <!-- TAB 4: Instance Live Game Logs -->
      <div v-else class="card mb-4 flex min-h-0 flex-1 flex-col overflow-hidden sm:mb-5">
        <div class="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-[color:var(--glass-border-outer)] px-4 py-2.5">
          <div class="flex items-center gap-1">
            <button
              v-for="lvl in (['ALL', 'INFO', 'WARN', 'ERROR'] as const)"
              :key="lvl"
              class="rounded-lg px-2.5 py-1 font-mono text-[11px] font-semibold transition"
              :class="
                logFilter === lvl
                  ? 'pigment-pill-active'
                  : 'text-muted hover:bg-black/8'
              "
              @click="logFilter = lvl"
            >
              {{ lvl }}
            </button>
          </div>

          <div class="flex flex-wrap items-center gap-2">
            <input
              v-model="logQuery"
              class="input-base w-44 py-1.5 text-xs"
              :placeholder="tr('关键词过滤...', 'Search logs...')"
            />
            <label class="flex cursor-pointer items-center gap-1.5 text-xs text-muted">
              <input v-model="autoScrollLogs" type="checkbox" class="accent-[color:var(--pigment-primary)]" />
              {{ tr('自动滚底', 'Auto-scroll') }}
            </label>
            <button class="btn-secondary py-1.5 text-xs" @click="appStore.logs = []">
              {{ tr('清空', 'Clear') }}
            </button>
            <button class="btn-primary py-1.5 text-xs" :disabled="exportingLogs" @click="exportInstanceLogs">
              <Archive class="h-3.5 w-3.5" />
              {{ tr('导出诊断包 (.zip)', 'Export .zip') }}
            </button>
          </div>
        </div>

        <div
          ref="logBoxRef"
          class="flex-1 select-text overflow-auto bg-[#1b242c] p-4 font-mono text-[12px] leading-relaxed text-linen-100"
        >
          <div v-if="filteredLogs.length === 0" class="py-12 text-center text-xs text-sage-200/70">
            {{ tr('暂无游戏输出日志。启动游戏后实时日志将流式显示在此处。', 'No game logs yet. Live output streams here while Minecraft is running.') }}
          </div>
          <div
            v-for="row in filteredLogs"
            :key="row.id"
            class="whitespace-pre-wrap break-all"
            :class="{
              'text-clay-300': row.level === 'ERROR',
              'text-ochre-300': row.level === 'WARN',
              'text-linen-100/90': row.level === 'INFO' || row.level === 'OTHER',
            }"
          >
            <span class="mr-2 select-none text-sage-300/60">{{ row.ts }}</span>{{ row.line }}
          </div>
        </div>
      </div>
    </template>

    <NewInstanceModal v-if="showNewModal" @close="showNewModal = false" />
  </div>
</template>
