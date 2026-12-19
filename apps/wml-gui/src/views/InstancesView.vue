<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { open, save } from '@tauri-apps/plugin-dialog'
import {
  ArrowLeft,
  ArrowUpCircle,
  Box,
  ChevronDown,
  ChevronUp,
  Download,
  ExternalLink,
  FolderOpen,
  Globe,
  HardDrive,
  Image,
  Layers,
  Loader2,
  Package,
  Play,
  Plus,
  RefreshCw,
  Search,
  Server,
  Sparkles,
  Trash2,
  Upload,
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
import { appStore, pushToast, refreshBootstrap } from '../lib/state'
import { tr } from '../lib/i18n'

const showNewModal = ref(false)
const detailTab = ref<'overview' | 'mods' | 'content'>('overview')
const detailLoading = ref(false)
const detail = ref<InstanceDetailData | null>(null)
const showAdvanced = ref(false)

const maxMem = ref(4096)
const minMem = ref(512)
const javaSel = ref('auto')
const isolated = ref(true)
const winW = ref('')
const winH = ref('')
const fullscreen = ref<'inherit' | 'true' | 'false'>('inherit')
const extraJvm = ref('')
const lwjglMode = ref<'inherit' | 'bundled' | 'system' | 'custom'>('inherit')
const lwjglPath = ref('')
const openalMode = ref<'inherit' | 'bundled' | 'system' | 'custom'>('inherit')
const openalPath = ref('')
const qpWorld = ref('')
const qpServer = ref('')
const qpRealms = ref('')
const savingSettings = ref(false)

const upgradeCheck = ref<LoaderUpgradeCheck | null>(null)
const upgrading = ref(false)

const exportingPack = ref(false)
const exportIncludeLocal = ref(true)
const exportIncludeSaves = ref(false)

const modsLoading = ref(false)
const modSubTab = ref<'installed' | 'browse'>('installed')
const mods = ref<InstalledMod[]>([])
const pendingMods = ref<ManualCurseForgeMod[]>([])
const modUpdates = ref<ModUpdateStatus[]>([])
const modSearchQuery = ref('')
const modSearchPage = ref<ModSearchPage | null>(null)
const modSearching = ref(false)
const modBusy = ref(false)

const installedModSlugs = computed(() => {
  const s = new Set<string>()
  for (const m of mods.value) {
    if (m.slug) s.add(m.slug.toLowerCase())
  }
  return s
})

const contentSub = ref<'worlds' | 'servers' | 'resourcepack' | 'shader'>('worlds')
const worlds = ref<WorldInfo[]>([])
const servers = ref<ServerEntry[]>([])
const newServerName = ref('')
const newServerAddr = ref('')
const newServerTex = ref<'prompt' | 'enabled' | 'disabled'>('prompt')
const packs = ref<ContentPackEntry[]>([])
const packQuery = ref('')
const packSearchPage = ref<ModSearchPage | null>(null)
const packBusy = ref(false)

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
  isolated.value = cfg.isolated ?? d.effective_isolated
  winW.value = cfg.window_width ? String(cfg.window_width) : ''
  winH.value = cfg.window_height ? String(cfg.window_height) : ''
  fullscreen.value =
    cfg.fullscreen === undefined
      ? 'inherit'
      : cfg.fullscreen
        ? 'true'
        : 'false'
  extraJvm.value = (cfg.extra_jvm_args ?? []).join(' ')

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
}

function openDetail(name: string) {
  detailTab.value = 'overview'
  upgradeCheck.value = null
  modUpdates.value = []
  modSearchPage.value = null
  packSearchPage.value = null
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
      max_memory_mb: String(maxMem.value),
      min_memory_mb: String(safeMin),
      isolated: isolated.value,
      window_width: winW.value.trim() || 'inherit',
      window_height: winH.value.trim() || 'inherit',
      fullscreen: fullscreen.value,
      extra_jvm_args: extraJvm.value.trim() || 'inherit',
      lwjgl: lwVal,
      openal: oaVal,
      qp_world: qpWorld.value.trim() || null,
      qp_server: qpServer.value.trim() || null,
      qp_realms: qpRealms.value.trim() || null,
      clear_qp: !qpWorld.value.trim() && !qpServer.value.trim() && !qpRealms.value.trim(),
    })
    await loadDetail(detail.value.instance.name)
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
    await loadDetail(detail.value.instance.name)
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
  if (appStore.accounts.length === 0) {
    pushToast('warn', tr('请先在「设置与换肤」中完成 Microsoft 正版登录', 'Please sign in with Microsoft first'))
    appStore.activeTab = 'settings'
    return
  }
  try {
    await api.instLaunch(name)
  } catch (err) {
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

async function loadMods() {
  if (!detail.value) return
  modsLoading.value = true
  try {
    const res = await api.modList(detail.value.instance.name)
    mods.value = res.mods
    pendingMods.value = res.pending_mods
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    modsLoading.value = false
  }
}

async function toggleMod(mod: InstalledMod) {
  if (!detail.value) return
  try {
    await api.modToggle(detail.value.instance.name, mod.base_filename, !mod.enabled)
    await loadMods()
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function removeMod(mod: InstalledMod) {
  if (!detail.value) return
  try {
    await api.modRemove(detail.value.instance.name, mod.base_filename)
    await loadMods()
  } catch (err) {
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
    await loadMods()
    pushToast('success', tr(`已添加 ${paths.length} 个本地 Mod`, `Added ${paths.length} local mod(s)`))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    modBusy.value = false
  }
}

async function searchMods(offset = 0) {
  if (!detail.value) return
  modSearching.value = true
  try {
    modSearchPage.value = await api.modSearch(detail.value.instance.name, modSearchQuery.value.trim(), offset, 12)
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    modSearching.value = false
  }
}

async function installModSlug(slug: string) {
  if (!detail.value) return
  modBusy.value = true
  try {
    const res = await api.modAdd(detail.value.instance.name, [slug], true)
    if (res.failed_targets.length > 0) {
      pushToast('error', res.failed_targets[0].reason)
    } else {
      pushToast('success', tr(`已安装模组 ${slug}`, `Installed mod ${slug}`))
    }
    await loadMods()
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    modBusy.value = false
  }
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

async function loadContent() {
  if (!detail.value) return
  const target = detail.value.instance.name
  try {
    if (contentSub.value === 'worlds') {
      worlds.value = await api.worldList(target)
    } else if (contentSub.value === 'servers') {
      servers.value = await api.serverList(target)
    } else {
      packs.value = await api.packList(target, contentSub.value)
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
  try {
    await api.worldRemove(detail.value.instance.name, world.folder)
    await loadContent()
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function addNewServer() {
  if (!detail.value || !newServerName.value.trim() || !newServerAddr.value.trim()) return
  try {
    await api.serverAdd(
      detail.value.instance.name,
      newServerName.value.trim(),
      newServerAddr.value.trim(),
      newServerTex.value,
    )
    newServerName.value = ''
    newServerAddr.value = ''
    await loadContent()
    pushToast('success', tr('服务器已添加', 'Server added'))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function removeServer(srv: ServerEntry) {
  if (!detail.value) return
  try {
    await api.serverRemove(detail.value.instance.name, String(srv.index))
    await loadContent()
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function addLocalPack() {
  if (!detail.value || (contentSub.value !== 'resourcepack' && contentSub.value !== 'shader')) return
  const picked = await open({
    multiple: true,
    filters: [{ name: 'Pack Archive', extensions: ['zip'] }],
  })
  if (!picked) return
  const list = Array.isArray(picked) ? picked : [picked]
  packBusy.value = true
  try {
    await api.packAdd(detail.value.instance.name, contentSub.value, list)
    await loadContent()
    pushToast('success', tr(`已导入 ${list.length} 个资源`, `Imported ${list.length} item(s)`))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    packBusy.value = false
  }
}

async function searchPacks(offset = 0) {
  if (!detail.value) return
  if (contentSub.value !== 'resourcepack' && contentSub.value !== 'shader') return
  packBusy.value = true
  try {
    packSearchPage.value = await api.packSearch(detail.value.instance.name, contentSub.value, packQuery.value.trim(), offset, 10)
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    packBusy.value = false
  }
}

async function installPackSlug(slug: string) {
  if (!detail.value || (contentSub.value !== 'resourcepack' && contentSub.value !== 'shader')) return
  packBusy.value = true
  try {
    const res = await api.packAdd(detail.value.instance.name, contentSub.value, [slug])
    if (res.failed.length > 0) pushToast('error', res.failed[0].reason)
    else pushToast('success', tr(`已安装 ${slug}`, `Installed ${slug}`))
    await loadContent()
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    packBusy.value = false
  }
}

async function togglePack(pack: ContentPackEntry) {
  if (!detail.value || (contentSub.value !== 'resourcepack' && contentSub.value !== 'shader')) return
  try {
    await api.packToggle(detail.value.instance.name, contentSub.value, pack.filename, !pack.enabled)
    await loadContent()
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function removePack(pack: ContentPackEntry) {
  if (!detail.value || (contentSub.value !== 'resourcepack' && contentSub.value !== 'shader')) return
  try {
    await api.packRemove(detail.value.instance.name, contentSub.value, pack.filename)
    await loadContent()
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

watch(detailTab, (t) => {
  if (t === 'mods') {
    loadMods()
    if (!modSearchPage.value) {
      searchMods(0)
    }
  }
  if (t === 'content') loadContent()
})

watch(contentSub, (sub) => {
  packSearchPage.value = null
  loadContent()
  if (sub === 'resourcepack' || sub === 'shader') {
    searchPacks(0)
  }
})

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
          <h1 class="glass-title text-lg">{{ tr('实例与模组库', 'Instances & Mods') }}</h1>
          <p class="truncate text-xs text-muted">
            {{ tr('点击卡片进入配置、模组、世界存档、服务器与光影包管理', 'Open any instance to configure settings, mods, worlds, servers, and packs') }}
          </p>
        </div>
        <button class="btn-primary shrink-0 text-xs" @click="showNewModal = true">
          <Plus class="h-4 w-4" />
          {{ tr('新建实例', 'New Instance') }}
        </button>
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
              <div class="mc-slot shrink-0">
                <McBlockIcon :kind="inst.loader" :size="36" />
              </div>
              <div class="flex items-center gap-1.5">
                <span class="rounded-md bg-black/8 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-muted">
                  #{{ inst.id }}
                </span>
                <span
                  v-if="appStore.selectedInstance === inst.name"
                  class="rounded-md bg-ochre-500/18 px-2 py-0.5 text-[10px] font-semibold text-ochre-600"
                >
                  {{ tr('默认', 'Default') }}
                </span>
              </div>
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

            <div class="flex items-center gap-1.5">
              <button
                v-if="appStore.selectedInstance !== inst.name"
                class="btn-secondary px-2.5 py-1 text-[11px]"
                @click="api.instUse(inst.name).then(refreshBootstrap)"
              >
                {{ tr('设为默认', 'Use') }}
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
            @click="api.openPath(detail.game_dir)"
          >
            <FolderOpen class="h-3.5 w-3.5 text-ochre-600" />
            {{ tr('打开目录', 'Open Folder') }}
          </button>
          <button
            v-if="detail"
            class="btn-primary text-xs"
            :disabled="appStore.runningGame.running || appStore.runningGame.launching"
            @click="launchInstance(detail.instance.name)"
          >
            <Play class="h-3.5 w-3.5 fill-current" />
            {{ tr('启动游戏', 'Launch') }}
          </button>
        </div>
      </div>

      <!-- Detail Segmented Tabs -->
      <div class="card-subtle inline-flex w-fit shrink-0 flex-wrap p-1">
        <button
          v-for="tab in [
            { id: 'overview', label: tr('概览与设置', 'Overview & Settings') },
            { id: 'mods', label: tr(`Mod 模组 (${detail?.content.mods_total ?? 0})`, `Mods (${detail?.content.mods_total ?? 0})`) },
            { id: 'content', label: tr('内容管理（存档/服务器/包）', 'Content (Worlds / Servers / Packs)') },
          ]"
          :key="tab.id"
          class="rounded-lg px-3.5 py-1.5 text-xs font-medium transition"
          :class="
            detailTab === tab.id
              ? 'pigment-pill-active shadow-sm'
              : 'text-muted hover:text-[color:var(--text-primary)]'
          "
          @click="detailTab = tab.id as 'overview' | 'mods' | 'content'"
        >
          {{ tab.label }}
        </button>
      </div>

      <div v-if="detailLoading || !detail" class="flex flex-1 items-center justify-center">
        <Loader2 class="h-6 w-6 animate-spin text-iris-400" />
      </div>

      <!-- TAB 1: Overview & Settings -->
      <div v-else-if="detailTab === 'overview'" class="scroll-stage min-h-0 flex-1 space-y-4 overflow-y-auto pr-1 pb-8">
        <div class="grid grid-cols-1 gap-4 lg:grid-cols-3">
          <div class="card space-y-4 p-5 lg:col-span-2">
            <div class="flex items-center justify-between">
              <h2 class="text-sm font-semibold">{{ tr('运行配置 (instance.toml)', 'Runtime Settings (instance.toml)') }}</h2>
              <button class="btn-primary py-1.5 text-xs" :disabled="savingSettings" @click="saveSettings">
                {{ savingSettings ? tr('保存中...', 'Saving...') : tr('保存设置', 'Save Settings') }}
              </button>
            </div>

            <!-- Custom Painterly Memory Slider -->
            <div>
              <div class="mb-2 flex items-center justify-between text-xs">
                <span class="text-muted">{{ tr('最大分配内存 (Xmx)', 'Max Memory (Xmx)') }}</span>
                <span class="font-mono font-bold tabular-nums text-iris-600 dark:text-iris-300">{{ maxMem }} MiB</span>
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

            <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <div>
                <label class="mb-1 block text-xs text-muted">{{ tr('Java 选择 (auto / 主版本 / 路径)', 'Java (auto / major / path)') }}</label>
                <div class="flex gap-1.5">
                  <input v-model="javaSel" class="input-base font-mono text-xs" />
                  <button class="btn-secondary shrink-0 px-2.5" @click="pickCustomPath('java')">
                    <FolderOpen class="h-3.5 w-3.5 text-ochre-500 dark:text-ochre-300" />
                  </button>
                </div>
              </div>
              <div>
                <label class="mb-1 block text-xs text-muted">{{ tr('最小内存 (Xms MiB)', 'Min Memory (Xms MiB)') }}</label>
                <input v-model.number="minMem" type="number" min="256" step="256" class="input-base font-mono text-xs" />
              </div>
              <div>
                <label class="mb-1 block text-xs text-muted">{{ tr('窗口宽度 (留空继承)', 'Window Width (optional)') }}</label>
                <input v-model="winW" type="number" class="input-base font-mono text-xs" placeholder="854" />
              </div>
              <div>
                <label class="mb-1 block text-xs text-muted">{{ tr('窗口高度 (留空继承)', 'Window Height (optional)') }}</label>
                <input v-model="winH" type="number" class="input-base font-mono text-xs" placeholder="480" />
              </div>
            </div>

            <div class="flex flex-wrap items-center gap-4 text-xs">
              <label class="flex cursor-pointer items-center gap-2 text-muted">
                <input v-model="isolated" type="checkbox" class="accent-iris-500" />
                {{ tr('启用独立版本隔离目录', 'Isolate game directory') }}
              </label>

              <div class="flex items-center gap-2">
                <span class="text-muted">{{ tr('全屏', 'Fullscreen') }}:</span>
                <select v-model="fullscreen" class="input-base w-auto py-1 text-xs">
                  <option value="inherit">{{ tr('继承全局', 'Inherit') }}</option>
                  <option value="true">{{ tr('开启', 'On') }}</option>
                  <option value="false">{{ tr('关闭', 'Off') }}</option>
                </select>
              </div>
            </div>

            <!-- Quick Play -->
            <div class="border-t border-[color:var(--border-subtle)] pt-3.5">
              <div class="mb-2 text-xs font-medium text-muted">
                {{ tr('快速游玩 Quick Play（三选一，启动直连）', 'Quick Play (choose at most one)') }}
              </div>
              <div class="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
                <input v-model="qpWorld" class="input-base text-xs" :placeholder="tr('直连存档名', 'World folder')" />
                <input v-model="qpServer" class="input-base font-mono text-xs" :placeholder="tr('服务器地址:端口', 'host:port')" />
                <input v-model="qpRealms" class="input-base font-mono text-xs" :placeholder="tr('Realms ID', 'Realms ID')" />
              </div>
            </div>

            <!-- Advanced Collapsible -->
            <div class="border-t border-[color:var(--border-subtle)] pt-3.5">
              <button
                type="button"
                class="flex w-full items-center justify-between text-xs font-semibold text-muted hover:text-[color:var(--text-primary)]"
                @click="showAdvanced = !showAdvanced"
              >
                <span>{{ tr('高级设置：额外 JVM 参数与 LWJGL / OpenAL 原生库覆盖', 'Advanced: Extra JVM Args & LWJGL / OpenAL Native Libs') }}</span>
                <ChevronUp v-if="showAdvanced" class="h-4 w-4" />
                <ChevronDown v-else class="h-4 w-4" />
              </button>

              <div v-if="showAdvanced" class="mt-3 space-y-3">
                <div>
                  <label class="mb-1 block text-xs text-muted">{{ tr('额外 JVM 参数（空格分隔）', 'Extra JVM Args (space-separated)') }}</label>
                  <input v-model="extraJvm" class="input-base font-mono text-xs" placeholder="-XX:+UseG1GC" />
                </div>

                <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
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
            </div>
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

      <!-- TAB 2: Mods -->
      <div v-else-if="detailTab === 'mods'" class="scroll-stage min-h-0 flex-1 space-y-4 overflow-y-auto pr-1 pb-8">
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

        <!-- Mods Mode Switcher (Installed vs Browse Modrinth) -->
        <div class="card flex shrink-0 flex-wrap items-center justify-between gap-3 px-4 py-3">
          <div class="card-subtle inline-flex p-1">
            <button
              type="button"
              class="rounded-lg px-3 py-1.5 text-xs font-medium transition"
              :class="modSubTab === 'installed' ? 'pigment-pill-active shadow-sm' : 'text-muted hover:text-[color:var(--text-primary)]'"
              @click="modSubTab = 'installed'"
            >
              {{ tr(`已安装模组 (${mods.length})`, `Installed (${mods.length})`) }}
            </button>
            <button
              type="button"
              class="rounded-lg px-3 py-1.5 text-xs font-medium transition"
              :class="modSubTab === 'browse' ? 'pigment-pill-active shadow-sm' : 'text-muted hover:text-[color:var(--text-primary)]'"
              @click="modSubTab = 'browse'; if (!modSearchPage) searchMods(0)"
            >
              {{ tr('浏览 Modrinth 热门模组', 'Browse Modrinth') }}
            </button>
          </div>

          <div class="flex flex-wrap items-center gap-2">
            <button class="btn-secondary text-xs" :disabled="modBusy" @click="addLocalJar">
              <Plus class="h-3.5 w-3.5 text-sage-600" />
              {{ tr('添加本地 .jar', 'Add Local .jar') }}
            </button>
            <button class="btn-secondary text-xs" :disabled="modBusy" @click="checkOrUpdateMods(true)">
              {{ tr('检查更新', 'Check Updates') }}
            </button>
            <button class="btn-secondary text-xs" :disabled="modBusy" @click="checkOrUpdateMods(false)">
              <Download class="h-3.5 w-3.5 pigment-text" />
              {{ tr('一键更新', 'Update All') }}
            </button>
          </div>
        </div>

        <!-- SUBTAB A: Browse & Search Modrinth (Auto-populated Popular Mods + Pagination) -->
        <div v-if="modSubTab === 'browse'" class="card flex flex-col gap-3 p-4">
          <div class="flex flex-wrap items-center gap-2">
            <input
              v-model="modSearchQuery"
              class="input-base max-w-md flex-1 text-xs"
              :placeholder="tr('留空浏览热门兼容模组，或输入关键词筛选（如 sodium, iris, jei）...', 'Leave empty to browse popular mods, or filter by keyword...')"
              @keyup.enter="searchMods(0)"
            />
            <button class="btn-primary text-xs" :disabled="modSearching" @click="searchMods(0)">
              <Search class="h-3.5 w-3.5" />
              {{ modSearchQuery.trim() ? tr('搜索', 'Search') : tr('刷新热门', 'Browse Popular') }}
            </button>
            <button
              v-if="modSearchQuery.trim()"
              class="btn-secondary text-xs"
              @click="modSearchQuery = ''; searchMods(0)"
            >
              {{ tr('恢复热门浏览', 'Reset') }}
            </button>
          </div>

          <div v-if="modSearching" class="flex items-center justify-center gap-2 py-8 text-xs text-muted">
            <Loader2 class="h-4 w-4 animate-spin pigment-text" />
            {{ tr('正在加载适配当前版本的 Modrinth 模组...', 'Loading compatible Modrinth mods...') }}
          </div>

          <template v-else-if="modSearchPage">
            <div class="flex flex-wrap items-center justify-between gap-2 text-xs text-muted">
              <span>
                {{
                  modSearchQuery.trim()
                    ? tr(`搜索结果（共 ${modSearchPage.total_hits.toLocaleString()} 个兼容模组）`, `Found ${modSearchPage.total_hits.toLocaleString()} compatible mods`)
                    : tr(`适配 ${detail.instance.minecraft_version} (${detail.instance.loader}) 的热门模组 · 共 ${modSearchPage.total_hits.toLocaleString()} 个`, `Popular for ${detail.instance.minecraft_version} (${detail.instance.loader}) · ${modSearchPage.total_hits.toLocaleString()} total`)
                }}
              </span>
              <div class="flex items-center gap-1.5 font-mono">
                <button
                  class="btn-secondary !px-2.5 !py-1 text-xs"
                  :disabled="modSearchPage.offset <= 0 || modSearching"
                  @click="searchMods(Math.max(0, modSearchPage.offset - modSearchPage.limit))"
                >
                  {{ tr('上一页', 'Prev') }}
                </button>
                <span class="px-1 text-[11px]">
                  {{ Math.floor(modSearchPage.offset / modSearchPage.limit) + 1 }} /
                  {{ Math.max(1, Math.ceil(modSearchPage.total_hits / modSearchPage.limit)) }}
                </span>
                <button
                  class="btn-secondary !px-2.5 !py-1 text-xs"
                  :disabled="modSearchPage.offset + modSearchPage.limit >= modSearchPage.total_hits || modSearching"
                  @click="searchMods(modSearchPage.offset + modSearchPage.limit)"
                >
                  {{ tr('下一页', 'Next') }}
                </button>
              </div>
            </div>

            <div class="grid grid-cols-[repeat(auto-fill,minmax(260px,1fr))] gap-2.5">
              <div
                v-for="hit in modSearchPage.hits"
                :key="hit.project_id"
                class="card-subtle flex flex-col justify-between gap-2.5 p-3"
              >
                <div class="min-w-0">
                  <div class="flex items-start justify-between gap-2">
                    <div class="truncate text-xs font-semibold">{{ hit.title }}</div>
                    <span class="shrink-0 font-mono text-[10px] text-faint">
                      {{ hit.downloads.toLocaleString() }} ↓
                    </span>
                  </div>
                  <div class="mt-1 line-clamp-2 text-[11px] leading-relaxed text-muted">
                    {{ hit.description }}
                  </div>
                </div>
                <div class="flex items-center justify-between gap-2 pt-1">
                  <span class="truncate font-mono text-[10px] text-faint">{{ hit.slug }}</span>
                  <span
                    v-if="installedModSlugs.has(hit.slug.toLowerCase())"
                    class="pigment-secondary-pill rounded-lg px-2.5 py-1 text-[11px] font-semibold"
                  >
                    {{ tr('已安装', 'Installed') }}
                  </span>
                  <button
                    v-else
                    class="btn-primary shrink-0 px-3 py-1 text-[11px]"
                    :disabled="modBusy"
                    @click="installModSlug(hit.slug)"
                  >
                    {{ tr('安装', 'Install') }}
                  </button>
                </div>
              </div>
            </div>
          </template>
        </div>

        <!-- SUBTAB B: Installed Mods List -->
        <div v-else class="card divide-y divide-[color:var(--border-subtle)] overflow-hidden">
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
            <span>{{ tr('该实例暂无已安装 Mod，你可以直接去 Modrinth 浏览安装，或拖入本地 .jar 文件。', 'No mods installed yet. Browse Modrinth or drop local .jar files.') }}</span>
            <button class="btn-primary text-xs" @click="modSubTab = 'browse'; if (!modSearchPage) searchMods(0)">
              {{ tr('去浏览热门 Modrinth 模组', 'Browse Popular Modrinth Mods') }}
            </button>
          </div>
        </div>
      </div>

      <!-- TAB 3: Content -->
      <div v-else class="scroll-stage min-h-0 flex-1 space-y-4 overflow-y-auto pr-1 pb-8">
        <div class="card-subtle inline-flex w-fit shrink-0 flex-wrap p-1">
          <button
            v-for="sub in [
              { id: 'worlds', icon: Globe, label: tr('世界存档', 'Worlds') },
              { id: 'servers', icon: Server, label: tr('服务器列表', 'Servers') },
              { id: 'resourcepack', icon: Image, label: tr('材质包', 'Resource Packs') },
              { id: 'shader', icon: Sparkles, label: tr('光影包', 'Shaders') },
            ]"
            :key="sub.id"
            class="inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition"
            :class="
              contentSub === sub.id
                ? 'pigment-pill-active shadow-sm'
                : 'text-muted hover:text-[color:var(--text-primary)]'
            "
            @click="contentSub = sub.id as 'worlds' | 'servers' | 'resourcepack' | 'shader'"
          >
            <component :is="sub.icon" class="h-3.5 w-3.5" />
            {{ sub.label }}
          </button>
        </div>

        <!-- Worlds -->
        <div v-if="contentSub === 'worlds'" class="card divide-y divide-[color:var(--border-subtle)] overflow-hidden">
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
                <HardDrive class="h-3.5 w-3.5 text-iris-500 dark:text-iris-300" />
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

        <!-- Servers -->
        <div v-else-if="contentSub === 'servers'" class="space-y-3">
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

        <!-- Resource Packs & Shaders -->
        <div v-else class="space-y-3">
          <div class="card space-y-3 p-4">
            <div class="flex flex-wrap items-center justify-between gap-2">
              <div class="flex flex-1 items-center gap-2">
                <input
                  v-model="packQuery"
                  class="input-base max-w-sm text-xs"
                  :placeholder="contentSub === 'resourcepack' ? tr('留空浏览热门材质包，或输入关键词...', 'Leave empty to browse popular resource packs...') : tr('留空浏览热门光影包，或输入关键词...', 'Leave empty to browse popular shaders...')"
                  @keyup.enter="searchPacks(0)"
                />
                <button class="btn-primary text-xs" :disabled="packBusy" @click="searchPacks(0)">
                  <Search class="h-3.5 w-3.5" />
                  {{ tr('搜索', 'Search') }}
                </button>
              </div>
              <button class="btn-secondary text-xs" :disabled="packBusy" @click="addLocalPack">
                <Layers class="h-3.5 w-3.5 text-ochre-500 dark:text-ochre-300" />
                {{ tr('导入本地 .zip', 'Import Local .zip') }}
              </button>
            </div>

            <div v-if="packSearchPage" class="grid max-h-52 grid-cols-1 gap-2 overflow-y-auto border-t border-[color:var(--border-subtle)] pt-3 sm:grid-cols-2">
              <div
                v-for="hit in packSearchPage.hits"
                :key="hit.project_id"
                class="card-subtle flex items-center justify-between gap-2 p-2.5"
              >
                <div class="min-w-0">
                  <div class="truncate text-xs font-semibold">{{ hit.title }}</div>
                  <div class="line-clamp-1 text-[11px] text-muted">{{ hit.description }}</div>
                </div>
                <button class="btn-primary shrink-0 px-2.5 py-1 text-[11px]" :disabled="packBusy" @click="installPackSlug(hit.slug)">
                  {{ tr('安装', 'Install') }}
                </button>
              </div>
            </div>
          </div>

          <div class="card divide-y divide-[color:var(--border-subtle)] overflow-hidden">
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
            <div v-if="packs.length === 0" class="p-8 text-center text-xs text-muted">
              {{ contentSub === 'resourcepack' ? tr('暂无材质包', 'No resource packs') : tr('暂无光影包', 'No shader packs') }}
            </div>
          </div>
        </div>
      </div>
    </template>

    <NewInstanceModal v-if="showNewModal" @close="showNewModal = false" />
  </div>
</template>
