<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { open, save } from '@tauri-apps/plugin-dialog'
import {
  Activity,
  Archive,
  Bug,
  Check,
  CheckCircle2,
  Coffee,
  Copy,
  Download,
  Droplets,
  ExternalLink,
  FolderOpen,
  Image as ImageIcon,
  Layers,
  Lightbulb,
  Loader2,
  LogIn,
  LogOut,
  MessageSquare,
  Palette,
  Pause,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  Square,
  Tag,
  Trash2,
  TriangleAlert,
  Upload,
  User,
  XCircle,
} from 'lucide-vue-next'
import SkinAvatar2D from '../components/SkinAvatar2D.vue'
import {
  api,
  extractErrorMessage,
  type DiscoveredJava,
  type DoctorReport,
  type WardrobeSkinItem,
} from '../lib/api'
import {
  applyBackgroundAndExtract,
  appStore,
  loadSavedBackground,
  pushToast,
  refreshBootstrap,
  refreshSkinProfile,
  setGlassMode,
  setGlassOpacity,
  setLiveVideoPalette,
  setReliefStrength,
  setSkinProfile,
  type SettingsSubTab,
} from '../lib/state'
import { tr } from '../lib/i18n'

const loggingIn = ref(false)
const skinBusy = ref(false)
const applyingWardrobeId = ref<string | null>(null)
const skinVariant = ref<'classic' | 'slim'>('classic')
const wardrobe = ref<WardrobeSkinItem[]>([])
const copiedCode = ref(false)

// Global Default Instance Config (config.toml)
const defMaxMem = ref(2048)
const defMinMem = ref(512)
const defJavaSel = ref('auto')
const defJavaAutoDl = ref(false)
const defIsolate = ref(true)
const defShowLog = ref(false)
const defWinW = ref('')
const defWinH = ref('')
const defFullscreen = ref(false)
const defExtraJvm = ref('')
const defLwjgl = ref('bundled')
const defOpenal = ref('bundled')
const savingDefaults = ref(false)

// Download Engine Config
const dlConcurrency = ref(12)
const dlConnectTimeout = ref(15)
const dlReadTimeout = ref(30)
const dlRetries = ref(3)
const dlSlots = ref(5)
const savingCfg = ref(false)
const bgBusy = ref(false)

// Cached Java & Environment Doctor (merged from old Tools page)
const javaLoading = ref(false)
const javaInstalling = ref<string | null>(null)
const defaultJavaSelection = ref('auto')
const runtimes = ref<DiscoveredJava[]>([])
const javaLoadedOnce = ref(false)
const doctorLoading = ref(false)
const doctorReport = ref<DoctorReport | null>(null)
const copiedEnvSummary = ref(false)
const exportingFeedbackBundle = ref(false)

const REPO_URL = 'https://github.com/WhiteBaiYi/wml'

const envSummaryText = computed(() => {
  const inst = appStore.selectedInstance ?? '(none)'
  const javaSel = appStore.config?.java?.selection ?? 'auto'
  return [
    `- WML Version: v${appStore.version}`,
    `- Platform: ${appStore.os}/${appStore.arch}`,
    `- UI Style: ${appStore.glassMode}`,
    `- Instances: ${appStore.instances.length} (default: ${inst})`,
    `- Global Java: ${javaSel}`,
  ].join('\n')
})

function openBugReportUrl() {
  const body = encodeURIComponent(
    `### 问题描述 / Bug Description\n请简要描述遇到的问题与复现步骤：\n\n### 运行环境 / Environment\n${envSummaryText.value}\n\n### 日志附件 / Diagnostics\n（可在「设置 → 反馈」点击「导出脱敏诊断包 (.zip)」并拖入此处）\n`,
  )
  const title = encodeURIComponent(`[Bug] `)
  void openFolder(`${REPO_URL}/issues/new?labels=bug&title=${title}&body=${body}`)
}

function openFeatureRequestUrl() {
  const body = encodeURIComponent(
    `### 功能建议 / Feature Request\n请描述希望增加或改进的功能：\n\n### 使用场景 / Motivation\n`,
  )
  const title = encodeURIComponent(`[Feature] `)
  void openFolder(`${REPO_URL}/issues/new?labels=enhancement&title=${title}&body=${body}`)
}

async function copyEnvSummary() {
  try {
    await navigator.clipboard.writeText(envSummaryText.value)
    copiedEnvSummary.value = true
    pushToast('success', tr('已复制环境摘要，可直接粘贴到反馈页面', 'Copied environment summary to clipboard'))
    setTimeout(() => (copiedEnvSummary.value = false), 2000)
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function exportFeedbackDiagnostics() {
  exportingFeedbackBundle.value = true
  try {
    const picked = await save({
      defaultPath: `wml-diagnostics-v${appStore.version}.zip`,
      filters: [{ name: 'ZIP Archive', extensions: ['zip'] }],
    })
    if (!picked) return
    const out = await api.logExport(picked, appStore.selectedInstance ?? undefined)
    pushToast('success', tr(`脱敏诊断包已导出：${out}`, `Exported diagnostic bundle: ${out}`))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    exportingFeedbackBundle.value = false
  }
}

async function loadJava(forceRefresh = false) {
  javaLoading.value = true
  try {
    const res = await api.javaList(forceRefresh)
    defaultJavaSelection.value = res.default_selection ?? 'auto'
    runtimes.value = Array.isArray(res.runtimes) ? res.runtimes : []
    javaLoadedOnce.value = true
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    javaLoading.value = false
  }
}

async function installJava(major: string) {
  javaInstalling.value = major
  try {
    const res = await api.javaAdd(major)
    pushToast('success', tr(`已安装官方 Java ${res.version_name}`, `Installed Mojang Java ${res.version_name}`))
    await loadJava(true)
  } catch (err) {
    const msg = extractErrorMessage(err)
    if (!msg.toLowerCase().includes('cancelled')) {
      pushToast('error', msg)
    }
  } finally {
    javaInstalling.value = null
  }
}

async function cancelJavaInstall() {
  await api.taskCancel().catch(() => {})
  javaInstalling.value = null
}

async function setDefaultJava(spec: string) {
  try {
    await api.javaUse(spec)
    defaultJavaSelection.value = spec
    defJavaSel.value = spec
    await refreshBootstrap()
    pushToast('success', tr(`默认 Java 已设为 ${spec}`, `Default Java set to ${spec}`))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function removeJava(component: string) {
  try {
    await api.javaRemove(component)
    pushToast('success', tr(`已移除托管运行时 ${component}`, `Removed managed runtime ${component}`))
    await loadJava(true)
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function runDoctorCheck() {
  doctorLoading.value = true
  try {
    doctorReport.value = await api.toolsDoctor()
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    doctorLoading.value = false
  }
}

function doctorLabel(id: string): string {
  const map: Record<string, [string, string]> = {
    config_dir: ['配置目录', 'Config Directory'],
    data_dir: ['游戏数据目录', 'Game Data Directory'],
    secrets_dir: ['加密凭据目录', 'Encrypted Secrets Directory'],
    msa_client_id: ['Microsoft Client ID', 'Microsoft Client ID'],
    java: ['Java 运行时探测', 'Java Runtime Detection'],
    default_instance: ['默认启动实例', 'Default Instance'],
  }
  const pair = map[id]
  return pair ? tr(pair[0], pair[1]) : id
}

const activeAccount = computed(
  () => appStore.accounts.find((a) => a.username === appStore.selectedAccount) ?? appStore.accounts[0] ?? null,
)

function syncConfigForm() {
  const cfg = appStore.config
  if (!cfg) return
  defMaxMem.value = cfg.max_memory_mb
  defMinMem.value = cfg.min_memory_mb
  defJavaSel.value = cfg.java?.selection || 'auto'
  defJavaAutoDl.value = Boolean(cfg.java?.auto_download)
  defIsolate.value = Boolean(cfg.isolate_versions)
  defShowLog.value = Boolean(cfg.show_game_log)
  defWinW.value = cfg.window_width ? String(cfg.window_width) : ''
  defWinH.value = cfg.window_height ? String(cfg.window_height) : ''
  defFullscreen.value = Boolean(cfg.fullscreen)
  defExtraJvm.value = (cfg.extra_jvm_args ?? []).join(' ')
  defLwjgl.value = cfg.native_libs?.lwjgl || 'bundled'
  defOpenal.value = cfg.native_libs?.openal || 'bundled'

  dlConcurrency.value = cfg.max_concurrent_downloads
  dlConnectTimeout.value = cfg.connect_timeout_secs
  dlReadTimeout.value = cfg.read_timeout_secs
  dlRetries.value = cfg.download_retries
  dlSlots.value = cfg.progress_slots
}

watch(() => appStore.config, syncConfigForm, { immediate: true })

async function pickDefaultJavaPath() {
  const picked = await open({ multiple: false })
  if (typeof picked === 'string') defJavaSel.value = picked
}

async function saveGlobalInstanceDefaults() {
  savingDefaults.value = true
  try {
    const safeMin = Math.min(defMinMem.value, defMaxMem.value)
    defMinMem.value = safeMin
    await api.cfgSet('max_memory_mb', String(defMaxMem.value))
    await api.cfgSet('min_memory_mb', String(safeMin))
    await api.cfgSet('java.selection', defJavaSel.value.trim() || 'auto')
    await api.cfgSet('java.auto_download', String(defJavaAutoDl.value))
    await api.cfgSet('isolate_versions', String(defIsolate.value))
    await api.cfgSet('show_game_log', String(defShowLog.value))
    await api.cfgSet('window_width', String(defWinW.value ?? '').trim() || 'none')
    await api.cfgSet('window_height', String(defWinH.value ?? '').trim() || 'none')
    await api.cfgSet('fullscreen', String(defFullscreen.value))
    await api.cfgSet('extra_jvm_args', defExtraJvm.value.trim())
    await api.cfgSet('native_libs.lwjgl', defLwjgl.value)
    await api.cfgSet('native_libs.openal', defOpenal.value)
    await refreshBootstrap()
    pushToast('success', tr('全局默认实例配置已保存到 config.toml', 'Global default instance settings saved'))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    savingDefaults.value = false
  }
}

async function pickCustomBackground() {
  const picked = await open({
    multiple: false,
    filters: [
      {
        name: 'Wallpaper Image or Video',
        extensions: ['jpg', 'jpeg', 'png', 'webp', 'mp4', 'webm', 'mov'],
      },
    ],
  })
  if (typeof picked !== 'string') return
  bgBusy.value = true
  try {
    const info = await api.bgSet(picked)
    if (info.url && (info.kind === 'image' || info.kind === 'video')) {
      await applyBackgroundAndExtract(info.url, info.kind)
      pushToast(
        'success',
        info.kind === 'video'
          ? tr('已启用动态视频壁纸，并开启实时画面取色！', 'Applied live video wallpaper with real-time color extraction!')
          : tr('已应用自定义背景并提取真实画作色板！', 'Applied custom background & extracted faithful palette!'),
      )
    }
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    bgBusy.value = false
  }
}

async function resetBackground() {
  bgBusy.value = true
  try {
    await api.bgSet(null)
    await loadSavedBackground()
    pushToast('info', tr('已恢复梵高《鸢尾花》默认背景与色板', 'Restored default Van Gogh Irises artwork & palette'))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    bgBusy.value = false
  }
}

async function loadWardrobe() {
  try {
    wardrobe.value = await api.wardrobeList()
  } catch {
    wardrobe.value = []
  }
}

async function startMicrosoftLogin() {
  loggingIn.value = true
  appStore.deviceCode = { active: false, verificationUri: '', userCode: '' }
  try {
    const account = await api.authLogin()
    appStore.deviceCode.active = false
    await refreshBootstrap()
    await refreshSkinProfile()
    pushToast('success', tr(`正版登录成功：${account.username}`, `Signed in as ${account.username}`))
  } catch (err) {
    appStore.deviceCode.active = false
    pushToast('error', extractErrorMessage(err))
  } finally {
    loggingIn.value = false
  }
}

async function copyDeviceCode() {
  if (!appStore.deviceCode.userCode) return
  await navigator.clipboard.writeText(appStore.deviceCode.userCode)
  copiedCode.value = true
  setTimeout(() => (copiedCode.value = false), 2000)
}

async function switchAccount(username: string) {
  try {
    await api.authUse(username)
    await refreshBootstrap()
    await refreshSkinProfile()
    pushToast('success', tr(`已切换账号：${username}`, `Switched account to ${username}`))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function logoutAccount(username: string) {
  try {
    await api.authLogout(username)
    await refreshBootstrap()
    await refreshSkinProfile()
    pushToast('info', tr(`已登出账号：${username}`, `Signed out ${username}`))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function uploadSkin() {
  const picked = await open({
    multiple: false,
    filters: [{ name: 'Minecraft Skin PNG', extensions: ['png'] }],
  })
  if (typeof picked !== 'string') return
  skinBusy.value = true
  try {
    const res = await api.skinUpload(picked, skinVariant.value)
    setSkinProfile(res)
    if (res.profile.active_skin?.variant) {
      skinVariant.value = res.profile.active_skin.variant
    }
    pushToast('success', tr('皮肤已上传并同步到官方账号！', 'Skin uploaded and applied!'))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    skinBusy.value = false
  }
}

async function resetActiveSkin() {
  skinBusy.value = true
  try {
    const res = await api.skinReset()
    setSkinProfile(res)
    if (res.profile.active_skin?.variant) {
      skinVariant.value = res.profile.active_skin.variant
    }
    pushToast('success', tr('已重置为默认皮肤', 'Skin reset to default'))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    skinBusy.value = false
  }
}

async function toggleCape(capeId: string, currentlyActive: boolean) {
  skinBusy.value = true
  try {
    const updatedProfile = currentlyActive ? await api.capeHide() : await api.capeSet(capeId)
    setSkinProfile({
      profile: updatedProfile,
      active_skin_data_url: appStore.skinProfile?.active_skin_data_url,
    })
    pushToast(
      currentlyActive ? 'info' : 'success',
      currentlyActive ? tr('已隐藏披风', 'Cape hidden') : tr('已切换正版披风', 'Active cape updated'),
    )
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    skinBusy.value = false
  }
}

async function importToWardrobe() {
  const picked = await open({
    multiple: false,
    filters: [{ name: 'Minecraft Skin PNG', extensions: ['png'] }],
  })
  if (typeof picked !== 'string') return
  skinBusy.value = true
  try {
    await api.wardrobeImport(picked, skinVariant.value)
    await loadWardrobe()
    pushToast('success', tr('已保存到本地皮肤衣柜', 'Saved to local skin wardrobe'))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    skinBusy.value = false
  }
}

async function applyWardrobeSkin(id: string) {
  skinBusy.value = true
  applyingWardrobeId.value = id
  try {
    const res = await api.wardrobeApply(id)
    setSkinProfile(res)
    if (res.profile.active_skin?.variant) {
      skinVariant.value = res.profile.active_skin.variant
    }
    pushToast('success', tr('已从衣柜应用皮肤并刷新头像！', 'Applied skin from wardrobe!'))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    applyingWardrobeId.value = null
    skinBusy.value = false
  }
}

async function deleteWardrobeSkin(id: string) {
  try {
    await api.wardrobeRemove(id)
    await loadWardrobe()
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function setLanguage(lang: 'auto' | 'zh' | 'en') {
  try {
    await api.cfgSet('language', lang)
    await refreshBootstrap()
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function saveDownloadConfig() {
  savingCfg.value = true
  try {
    await api.cfgSet('max_concurrent_downloads', String(dlConcurrency.value))
    await api.cfgSet('connect_timeout_secs', String(dlConnectTimeout.value))
    await api.cfgSet('read_timeout_secs', String(dlReadTimeout.value))
    await api.cfgSet('download_retries', String(dlRetries.value))
    await api.cfgSet('progress_slots', String(dlSlots.value))
    await refreshBootstrap()
    pushToast('success', tr('下载引擎配置已保存', 'Download settings saved'))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    savingCfg.value = false
  }
}

async function openFolder(path?: string) {
  if (!path) return
  try {
    await api.openPath(path, true)
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function pickDefaultDataDir() {
  const picked = await open({ directory: true, multiple: false })
  if (typeof picked !== 'string') return
  try {
    await api.cfgSet('data_dir', picked)
    await refreshBootstrap()
    pushToast('success', tr(`默认游戏数据目录已修改为：${picked}`, `Default data directory set to: ${picked}`))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function resetDefaultDataDir() {
  try {
    await api.cfgSet('data_dir', 'none')
    await refreshBootstrap()
    pushToast('info', tr('已恢复默认游戏数据目录', 'Restored default game data directory'))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function forceRefreshSkin() {
  skinBusy.value = true
  try {
    await refreshSkinProfile(true)
    if (appStore.skinProfile?.profile.active_skin?.variant) {
      skinVariant.value = appStore.skinProfile.profile.active_skin.variant
    }
    pushToast('success', tr('已从 Mojang 刷新最新皮肤与披风', 'Refreshed latest skin & capes'))
  } finally {
    skinBusy.value = false
  }
}

watch(
  () => appStore.settingsSubTab,
  (tab) => {
    if (tab === 'java') {
      if (!javaLoadedOnce.value) loadJava(false)
      if (!doctorReport.value) runDoctorCheck()
    }
  },
  { immediate: true },
)

onMounted(async () => {
  await loadWardrobe()
  if (appStore.accounts.length > 0 && !appStore.skinProfile) {
    await refreshSkinProfile(false)
  }
  if (appStore.skinProfile?.profile.active_skin?.variant) {
    skinVariant.value = appStore.skinProfile.profile.active_skin.variant
  }
})
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col gap-4">
    <div class="card flex shrink-0 flex-wrap items-center justify-between gap-3 px-4 py-3">
      <div class="min-w-0">
        <h1 class="glass-title text-lg">{{ tr('设置', 'Settings') }}</h1>
        <p class="truncate text-xs text-muted">
          {{ tr('外观壁纸 · 账号与 2D 皮肤 · 全局游戏配置 · Java 与体检 · 反馈', 'Appearance · Account & Skins · Global Config · Java & Doctor · Feedback') }}
        </p>
      </div>

      <!-- Unified Settings Sub-Tabs -->
      <div class="card-subtle inline-flex shrink-0 flex-wrap p-1">
        <button
          v-for="tab in [
            { id: 'appearance', icon: Palette, label: tr('外观与壁纸', 'Appearance') },
            { id: 'account', icon: User, label: tr('账号与皮肤', 'Account & Skins') },
            { id: 'game', icon: SlidersHorizontal, label: tr('全局游戏设置', 'Game & Engine') },
            { id: 'java', icon: Coffee, label: tr('Java 与体检', 'Java & Doctor') },
            { id: 'feedback', icon: MessageSquare, label: tr('反馈', 'Feedback') },
          ]"
          :key="tab.id"
          type="button"
          class="inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition"
          :class="
            appStore.settingsSubTab === tab.id
              ? 'pigment-pill-active shadow-sm'
              : 'text-muted hover:text-[color:var(--text-primary)]'
          "
          @click="appStore.settingsSubTab = tab.id as SettingsSubTab"
        >
          <component :is="tab.icon" class="h-3.5 w-3.5" />
          {{ tab.label }}
        </button>
      </div>
    </div>

    <div class="scroll-stage min-h-0 flex-1 space-y-4 overflow-y-auto pr-1 pb-8">
      <!-- 1. Custom Background & 3 UI Style Modes Studio -->
      <section v-show="appStore.settingsSubTab === 'appearance'" class="card relief-surface p-5">
        <div class="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 class="flex items-center gap-2 text-sm font-semibold">
              <Palette class="h-4 w-4 pigment-text" />
              {{ tr('壁纸工坊 · 视觉风格与动态取色', 'Wallpaper Studio · UI Style & Dynamic Color') }}
            </h2>
            <p class="mt-0.5 text-xs text-muted">
              {{
                tr(
                  '支持图片与动态视频 (.mp4/.webm/.mov) 壁纸；自动识别黑白画作或彩色画作真实取色',
                  'Image & live video wallpapers with faithful monochrome detection & bold color extraction',
                )
              }}
            </p>
          </div>
          <div class="flex flex-wrap items-center gap-2">
            <button class="btn-primary text-xs" :disabled="bgBusy" @click="pickCustomBackground">
              <ImageIcon class="h-3.5 w-3.5" />
              {{ tr('选择图片 / 动态视频', 'Choose Image / Video') }}
            </button>
            <button
              v-if="appStore.hasCustomBackground"
              class="btn-secondary text-xs"
              :disabled="bgBusy"
              @click="resetBackground"
            >
              <RotateCcw class="h-3.5 w-3.5" />
              {{ tr('恢复《鸢尾花》', 'Reset to Irises') }}
            </button>
          </div>
        </div>

        <!-- 3 Distinct Style Mode Cards -->
        <div class="mt-4 grid grid-cols-1 gap-3 md:grid-cols-3">
          <button
            type="button"
            class="flex items-start gap-2.5 rounded-xl border p-3.5 text-left transition"
            :class="
              appStore.glassMode === 'tinted'
                ? 'pigment-pill-active border-[color:var(--pigment-primary-deep)] shadow-sm'
                : 'border-[color:var(--glass-border-outer)] bg-white/70 hover:bg-white/95'
            "
            @click="setGlassMode('tinted')"
          >
            <Palette class="mt-0.5 h-4 w-4 shrink-0" />
            <div class="min-w-0">
              <div class="text-xs font-semibold">{{ tr('取色液态玻璃', 'Tinted Liquid Glass') }}</div>
              <div class="mt-0.5 text-[11px] leading-snug" :class="appStore.glassMode === 'tinted' ? 'opacity-90' : 'text-muted'">
                {{ tr('玻璃本体大胆融入壁纸取色，浓彩琉璃与浮雕质感', 'Boldly pigmented glass panes tinted from wallpaper') }}
              </div>
            </div>
          </button>

          <button
            type="button"
            class="flex items-start gap-2.5 rounded-xl border p-3.5 text-left transition"
            :class="
              appStore.glassMode === 'clear'
                ? 'pigment-pill-active border-[color:var(--pigment-primary-deep)] shadow-sm'
                : 'border-[color:var(--glass-border-outer)] bg-white/70 hover:bg-white/95'
            "
            @click="setGlassMode('clear')"
          >
            <Droplets class="mt-0.5 h-4 w-4 shrink-0" />
            <div class="min-w-0">
              <div class="text-xs font-semibold">{{ tr('纯净液态玻璃 (macOS)', 'Pure Liquid Glass') }}</div>
              <div class="mt-0.5 text-[11px] leading-snug" :class="appStore.glassMode === 'clear' ? 'opacity-90' : 'text-muted'">
                {{ tr('无色水感折射玻璃，带边缘光晕折射与透明度滑块', 'Colorless water-clear optical refraction glass + opacity slider') }}
              </div>
            </div>
          </button>

          <button
            type="button"
            class="flex items-start gap-2.5 rounded-xl border p-3.5 text-left transition"
            :class="
              appStore.glassMode === 'md3'
                ? 'pigment-pill-active border-[color:var(--pigment-primary-deep)] shadow-sm'
                : 'border-[color:var(--glass-border-outer)] bg-white/70 hover:bg-white/95'
            "
            @click="setGlassMode('md3')"
          >
            <Layers class="mt-0.5 h-4 w-4 shrink-0" />
            <div class="min-w-0">
              <div class="text-xs font-semibold">{{ tr('Material Design 3', 'Material Design 3') }}</div>
              <div class="mt-0.5 text-[11px] leading-snug" :class="appStore.glassMode === 'md3' ? 'opacity-90' : 'text-muted'">
                {{ tr('纯正 MD3 色阶实体卡片与胶囊按钮，零模糊更锐利', 'Clean Material You tonal surfaces & pill buttons, zero blur') }}
              </div>
            </div>
          </button>
        </div>

        <div class="mt-4 grid grid-cols-1 gap-4 md:grid-cols-12">
          <!-- Wallpaper Preview Frame -->
          <div class="mc-slot overflow-hidden md:col-span-4">
            <video
              v-if="appStore.backgroundKind === 'video'"
              :key="appStore.backgroundUrl"
              :src="appStore.backgroundUrl"
              class="h-32 w-full rounded-lg object-cover"
              autoplay
              loop
              muted
              playsinline
            />
            <img
              v-else
              :src="appStore.backgroundUrl"
              alt="Background preview"
              class="h-32 w-full rounded-lg object-cover"
            />
          </div>

          <!-- Extracted Swatches + Mode-Specific Controls -->
          <div class="card-subtle flex flex-col justify-between gap-3 p-3.5 md:col-span-8">
            <div>
              <div class="mb-2 flex items-center justify-between gap-2">
                <span class="glass-kicker">
                  {{
                    appStore.palette.isMonochrome
                      ? tr('检测到黑白画作 · 自动启用纯粹石墨单色色板', 'Monochrome Artwork Detected · Graphite Palette')
                      : appStore.backgroundKind === 'video'
                        ? tr('动态视频实时提取色板', 'Live Video Extracted Palette')
                        : tr('从当前背景提取的 5 组真实纯色色板', '5-Pigment Extracted Palette')
                  }}
                </span>
              </div>
              <div class="grid grid-cols-2 gap-2 sm:grid-cols-5">
                <div
                  v-for="sw in [
                    { label: tr('主色', 'Primary'), color: appStore.palette.primary },
                    { label: tr('辅色', 'Second'), color: appStore.palette.secondary },
                    { label: tr('亮色', 'Accent'), color: appStore.palette.accent },
                    { label: tr('暖色', 'Warm'), color: appStore.palette.fourth },
                    { label: tr('底色', 'Surface'), color: appStore.palette.tintedSwatch },
                  ]"
                  :key="sw.label"
                  class="flex items-center gap-1.5 rounded-lg border border-[color:var(--glass-border-outer)] bg-white/85 px-2 py-1.5"
                >
                  <span
                    class="h-5 w-5 shrink-0 rounded-md border border-black/15 shadow-inner transition-colors duration-500"
                    :style="{ backgroundColor: sw.color }"
                  />
                  <div class="min-w-0">
                    <div class="text-[10px] font-semibold leading-tight">{{ sw.label }}</div>
                    <div class="truncate font-mono text-[9px] text-faint">{{ sw.color }}</div>
                  </div>
                </div>
              </div>
            </div>

            <!-- Sliders: Opacity ONLY in Pure Liquid Glass ('clear'); Relief ONLY in Glass modes ('clear'/'tinted') -->
            <div v-if="appStore.glassMode !== 'md3'" class="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <div v-if="appStore.glassMode === 'clear'">
                <div class="mb-1 flex items-center justify-between text-xs">
                  <span class="font-medium text-muted">{{ tr('纯净玻璃透明度（如水 ↔ 雾感）', 'Clear Glass Opacity') }}</span>
                  <span class="font-mono text-xs font-semibold tabular-nums">
                    {{ Math.round(appStore.glassOpacity * 100) }}%
                  </span>
                </div>
                <input
                  type="range"
                  min="0.04"
                  max="0.68"
                  step="0.02"
                  :value="appStore.glassOpacity"
                  class="iris-range w-full"
                  @input="setGlassOpacity(Number(($event.target as HTMLInputElement).value))"
                />
              </div>

              <div>
                <div class="mb-1 flex items-center justify-between text-xs">
                  <span class="font-medium text-muted">{{ tr('背景拆解浮雕纹理强度', 'Bas-Relief Texture') }}</span>
                  <span class="font-mono text-xs font-semibold tabular-nums">
                    {{ Math.round((appStore.reliefStrength / 0.3) * 100) }}%
                  </span>
                </div>
                <input
                  type="range"
                  min="0"
                  max="0.30"
                  step="0.02"
                  :value="appStore.reliefStrength"
                  class="iris-range w-full"
                  @input="setReliefStrength(Number(($event.target as HTMLInputElement).value))"
                />
              </div>
            </div>

            <div v-else class="text-xs leading-relaxed text-muted">
              {{
                tr(
                  'Material Design 3 模式采用实色 Tonal 表面与动态取色胶囊控件，自动关闭透明与浮雕模糊以提供最高阅读清晰度。',
                  'Material Design 3 uses solid tonal surfaces and dynamic pill controls with blur and transparency disabled for maximum clarity.',
                )
              }}
            </div>

            <div v-if="appStore.backgroundKind === 'video'" class="flex flex-wrap items-center gap-3 pt-1">
              <label class="flex cursor-pointer items-center gap-1.5 text-xs text-muted">
                <input
                  type="checkbox"
                  :checked="appStore.liveVideoPalette"
                  class="accent-[color:var(--pigment-primary)]"
                  @change="setLiveVideoPalette(($event.target as HTMLInputElement).checked)"
                />
                {{ tr('动态视频实时取色', 'Live Video Extract') }}
              </label>
              <button
                class="btn-secondary !px-2.5 !py-1 text-xs"
                @click="appStore.videoPaused = !appStore.videoPaused"
              >
                <Play v-if="appStore.videoPaused" class="h-3.5 w-3.5" />
                <Pause v-else class="h-3.5 w-3.5" />
                {{ appStore.videoPaused ? tr('播放壁纸', 'Play') : tr('暂停壁纸', 'Pause') }}
              </button>
            </div>
          </div>
        </div>
      </section>

      <!-- 2. Global Default Instance Settings (config.toml) -->
      <section v-show="appStore.settingsSubTab === 'game'" class="card space-y-4 p-5">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h2 class="flex items-center gap-2 text-sm font-semibold">
              <SlidersHorizontal class="h-4 w-4 pigment-text" />
              {{ tr('全局默认实例配置 (config.toml)', 'Global Default Instance Settings (config.toml)') }}
            </h2>
            <p class="mt-0.5 text-xs text-muted">
              {{ tr('未单独覆写的实例将自动继承以下默认内存、Java、窗口、隔离与原生库策略', 'Instances without overrides inherit these defaults for memory, Java, window, isolation, and native libs') }}
            </p>
          </div>
          <button class="btn-primary py-1.5 text-xs" :disabled="savingDefaults" @click="saveGlobalInstanceDefaults">
            {{ savingDefaults ? tr('保存中...', 'Saving...') : tr('保存默认配置', 'Save Defaults') }}
          </button>
        </div>

        <div>
          <div class="mb-1.5 flex items-center justify-between text-xs">
            <span class="text-muted">{{ tr('全局默认最大内存 (Xmx)', 'Default Max Memory (Xmx)') }}</span>
            <span class="pigment-text font-mono font-semibold tabular-nums">{{ defMaxMem }} MiB</span>
          </div>
          <input
            v-model.number="defMaxMem"
            type="range"
            min="512"
            max="16384"
            step="256"
            class="iris-range w-full"
          />
        </div>

        <div class="grid grid-cols-1 gap-3 text-xs sm:grid-cols-2 lg:grid-cols-4">
          <div>
            <label class="mb-1 block text-muted">{{ tr('默认最小内存 (Xms MiB)', 'Min Memory (MiB)') }}</label>
            <input v-model.number="defMinMem" type="number" min="256" step="256" class="input-base font-mono text-xs" />
          </div>

          <div>
            <label class="mb-1 block text-muted">{{ tr('默认 Java (auto/版本/路径)', 'Default Java') }}</label>
            <div class="flex gap-1.5">
              <input v-model="defJavaSel" class="input-base font-mono text-xs" />
              <button class="btn-secondary shrink-0 px-2" @click="pickDefaultJavaPath">
                <FolderOpen class="h-3.5 w-3.5" />
              </button>
            </div>
          </div>

          <div>
            <label class="mb-1 block text-muted">{{ tr('默认窗口宽度', 'Window Width') }}</label>
            <input v-model="defWinW" type="number" class="input-base font-mono text-xs" placeholder="854" />
          </div>

          <div>
            <label class="mb-1 block text-muted">{{ tr('默认窗口高度', 'Window Height') }}</label>
            <input v-model="defWinH" type="number" class="input-base font-mono text-xs" placeholder="480" />
          </div>

          <div class="sm:col-span-2">
            <label class="mb-1 block text-muted">{{ tr('全局额外 JVM 参数（空格分隔）', 'Global Extra JVM Args') }}</label>
            <input v-model="defExtraJvm" class="input-base font-mono text-xs" placeholder="-XX:+UseG1GC" />
          </div>

          <div>
            <label class="mb-1 block text-muted">{{ tr('默认 LWJGL 原生库', 'Default LWJGL') }}</label>
            <select v-model="defLwjgl" class="input-base text-xs">
              <option value="bundled">bundled</option>
              <option value="system">system</option>
              <option v-if="defLwjgl === 'custom'" value="custom">custom</option>
            </select>
          </div>

          <div>
            <label class="mb-1 block text-muted">{{ tr('默认 OpenAL 原生库', 'Default OpenAL') }}</label>
            <select v-model="defOpenal" class="input-base text-xs">
              <option value="bundled">bundled</option>
              <option value="system">system</option>
              <option v-if="defOpenal === 'custom'" value="custom">custom</option>
            </select>
          </div>
        </div>

        <div class="flex flex-wrap items-center gap-x-5 gap-y-2 pt-1 text-xs text-muted">
          <label class="flex cursor-pointer items-center gap-2">
            <input v-model="defIsolate" type="checkbox" class="accent-[color:var(--pigment-primary)]" />
            {{ tr('默认启用版本隔离', 'Isolate versions by default') }}
          </label>
          <label class="flex cursor-pointer items-center gap-2">
            <input v-model="defJavaAutoDl" type="checkbox" class="accent-[color:var(--pigment-primary)]" />
            {{ tr('缺少适配 Java 时自动下载 Mojang 官方运行时', 'Auto-download official Mojang Java when missing') }}
          </label>
          <label class="flex cursor-pointer items-center gap-2">
            <input v-model="defFullscreen" type="checkbox" class="accent-[color:var(--pigment-primary)]" />
            {{ tr('默认全屏启动', 'Start fullscreen') }}
          </label>
          <label class="flex cursor-pointer items-center gap-2">
            <input v-model="defShowLog" type="checkbox" class="accent-[color:var(--pigment-primary)]" />
            {{ tr('默认输出实时游戏日志', 'Stream game logs by default') }}
          </label>
        </div>
      </section>

      <!-- 3. Official Microsoft Accounts -->
      <section v-show="appStore.settingsSubTab === 'account'" class="card p-5">
        <div class="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 class="text-sm font-semibold">{{ tr('官方 Microsoft 账号', 'Official Microsoft Accounts') }}</h2>
            <p class="mt-0.5 text-xs text-muted">
              {{ tr('凭据经 OS 密钥环或本地 AEAD 加密库隔离保存，绝不明文落盘', 'Credentials encrypted in OS keyring or local AEAD vault') }}
            </p>
          </div>
          <button class="btn-primary text-xs" :disabled="loggingIn" @click="startMicrosoftLogin">
            <Loader2 v-if="loggingIn" class="h-3.5 w-3.5 animate-spin" />
            <LogIn v-else class="h-3.5 w-3.5" />
            {{ loggingIn ? tr('等待授权中...', 'Waiting for sign-in...') : tr('添加 Microsoft 账号', 'Sign In with Microsoft') }}
          </button>
        </div>

        <div v-if="appStore.deviceCode.active" class="card-subtle mt-4 p-4">
          <div class="flex flex-wrap items-center justify-between gap-3">
            <div>
              <div class="pigment-text text-xs font-semibold">
                {{ tr('请在浏览器打开验证页面并输入下方一次性代码：', 'Open the verification link and enter this one-time code:') }}
              </div>
              <div class="mt-2.5 flex flex-wrap items-center gap-2.5">
                <span class="pigment-pill-active rounded-xl px-4 py-1.5 font-mono text-lg font-bold tracking-widest">
                  {{ appStore.deviceCode.userCode }}
                </span>
                <button class="btn-secondary text-xs" @click="copyDeviceCode">
                  <Check v-if="copiedCode" class="h-3.5 w-3.5 pigment-secondary-text" />
                  <Copy v-else class="h-3.5 w-3.5" />
                  {{ copiedCode ? tr('已复制', 'Copied') : tr('复制代码', 'Copy Code') }}
                </button>
                <button class="btn-primary text-xs" @click="openFolder(appStore.deviceCode.verificationUri)">
                  <ExternalLink class="h-3.5 w-3.5" />
                  {{ tr('打开验证页', 'Open Link') }}
                </button>
              </div>
            </div>
            <div class="flex items-center gap-2 text-xs text-muted">
              <Loader2 class="h-4 w-4 animate-spin pigment-text" />
              {{ tr('自动轮询授权状态...', 'Polling authorization...') }}
            </div>
          </div>
        </div>

        <div
          v-if="appStore.accounts.length > 0"
          class="mt-4 grid grid-cols-[repeat(auto-fill,minmax(240px,1fr))] gap-2.5"
        >
          <div
            v-for="acc in appStore.accounts"
            :key="acc.username"
            class="flex items-center justify-between gap-2 rounded-xl border px-3.5 py-2.5"
            :class="
              acc.username === appStore.selectedAccount
                ? 'border-[color:var(--pigment-primary)] bg-[color:var(--pigment-primary-soft)]'
                : 'border-[color:var(--glass-border-outer)] bg-[color:var(--glass-well)]'
            "
          >
            <div class="min-w-0">
              <div class="flex items-center gap-1.5">
                <span class="truncate text-sm font-semibold">{{ acc.username }}</span>
                <ShieldCheck v-if="acc.ownership_verified" class="h-3.5 w-3.5 shrink-0 pigment-secondary-text" />
              </div>
              <div class="font-mono text-[11px] text-faint">{{ acc.storage }}</div>
            </div>
            <div class="flex shrink-0 items-center gap-1.5">
              <button
                v-if="acc.username !== appStore.selectedAccount"
                class="btn-secondary px-2.5 py-1 text-xs"
                @click="switchAccount(acc.username)"
              >
                {{ tr('切换', 'Use') }}
              </button>
              <button class="btn-danger px-2 py-1 text-xs" :title="tr('登出', 'Sign out')" @click="logoutAccount(acc.username)">
                <LogOut class="h-3.5 w-3.5" />
              </button>
            </div>
          </div>
        </div>
      </section>

      <!-- 4. 2D Skin & Cape Studio -->
      <section v-show="appStore.settingsSubTab === 'account'" class="card p-5">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h2 class="text-sm font-semibold">{{ tr('2D 皮肤与正版披风', '2D Skin & Cape Studio') }}</h2>
            <p class="mt-0.5 text-xs text-muted">
              {{ tr('支持标准 64×64 / 64×32 PNG，本地衣柜一键换肤', 'Standard 64x64 / 64x32 PNG upload & local wardrobe') }}
            </p>
          </div>
          <button
            v-if="activeAccount"
            class="btn-secondary text-xs"
            :disabled="skinBusy"
            @click="forceRefreshSkin()"
          >
            <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': skinBusy }" />
            {{ tr('刷新皮肤', 'Refresh') }}
          </button>
        </div>

        <div v-if="activeAccount" class="mt-4 grid grid-cols-1 gap-4 xl:grid-cols-2">
          <div class="card-subtle flex flex-col justify-between gap-4 p-4">
            <div class="flex flex-wrap items-center gap-4">
              <div class="mc-slot shrink-0">
                <SkinAvatar2D :src="appStore.skinProfile?.active_skin_data_url" :size="68" mode="head" rounded="rounded-md" />
              </div>
              <div class="mc-slot shrink-0">
                <SkinAvatar2D :src="appStore.skinProfile?.active_skin_data_url" :size="68" mode="sheet" rounded="rounded-md" />
              </div>
              <div class="min-w-0 space-y-1.5">
                <div class="text-sm font-semibold">{{ activeAccount.username }}</div>
                <div class="font-mono text-xs text-muted">
                  {{
                    appStore.skinProfile?.profile.active_skin
                      ? `${tr('当前模型', 'Model')}: ${appStore.skinProfile.profile.active_skin.variant}`
                      : tr('默认皮肤', 'Default Skin')
                  }}
                </div>
                <div class="flex flex-wrap items-center gap-1.5 pt-0.5">
                  <button
                    v-for="v in (['classic', 'slim'] as const)"
                    :key="v"
                    class="rounded-lg border px-2.5 py-0.5 text-[11px] font-medium transition"
                    :class="
                      skinVariant === v
                        ? 'pigment-pill-active border-[color:var(--pigment-primary-deep)]'
                        : 'border-[color:var(--glass-border-outer)] bg-white/70 text-muted'
                    "
                    @click="skinVariant = v"
                  >
                    {{ v === 'classic' ? 'Classic (4px)' : 'Slim (3px)' }}
                  </button>
                </div>
              </div>
            </div>

            <div class="flex flex-wrap gap-2">
              <button class="btn-primary text-xs" :disabled="skinBusy" @click="uploadSkin">
                <Upload class="h-3.5 w-3.5" />
                {{ tr('上传 PNG 皮肤并生效', 'Upload PNG Skin') }}
              </button>
              <button class="btn-secondary text-xs" :disabled="skinBusy" @click="resetActiveSkin">
                <RotateCcw class="h-3.5 w-3.5" />
                {{ tr('重置默认', 'Reset Default') }}
              </button>
            </div>

            <div
              v-if="appStore.skinProfile && appStore.skinProfile.profile.capes.length > 0"
              class="border-t border-[color:var(--glass-border-outer)] pt-3"
            >
              <div class="mb-2 text-xs font-medium text-muted">
                {{ tr('已拥有正版披风（点击切换/隐藏）', 'Owned Capes (click to equip / hide)') }}
              </div>
              <div class="flex flex-wrap gap-1.5">
                <button
                  v-for="cape in appStore.skinProfile.profile.capes"
                  :key="cape.id"
                  class="inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1 text-xs font-medium transition"
                  :class="
                    cape.active
                      ? 'pigment-pill-active border-[color:var(--pigment-primary-deep)]'
                      : 'border-[color:var(--glass-border-outer)] bg-white/70 text-muted'
                  "
                  :disabled="skinBusy"
                  @click="toggleCape(cape.id, cape.active)"
                >
                  <Sparkles v-if="cape.active" class="h-3 w-3" />
                  {{ cape.alias }}
                </button>
              </div>
            </div>
          </div>

          <div class="card-subtle flex flex-col gap-3 p-4">
            <div class="flex items-center justify-between">
              <div class="glass-kicker">
                {{ tr('本地皮肤衣柜', 'Local Skin Wardrobe') }} ({{ wardrobe.length }})
              </div>
              <button class="btn-secondary px-2.5 py-1 text-xs" :disabled="skinBusy" @click="importToWardrobe">
                <Plus class="h-3.5 w-3.5 pigment-text" />
                {{ tr('导入 PNG', 'Add PNG') }}
              </button>
            </div>

            <div v-if="wardrobe.length > 0" class="grid max-h-52 grid-cols-1 gap-2 overflow-y-auto pr-1">
              <div
                v-for="item in wardrobe"
                :key="item.id"
                class="flex items-center justify-between gap-2 rounded-xl border border-[color:var(--glass-border-outer)] bg-white/80 px-3 py-2"
              >
                <div class="flex min-w-0 items-center gap-2.5">
                  <SkinAvatar2D :src="item.data_url" :size="36" mode="head" rounded="rounded-lg" />
                  <div class="min-w-0">
                    <div class="truncate text-xs font-semibold">{{ item.name }}</div>
                    <div class="font-mono text-[10px] text-faint">
                      {{ item.variant }} · {{ item.width }}×{{ item.height }}
                    </div>
                  </div>
                </div>
                <div class="flex shrink-0 items-center gap-1.5">
                  <span
                    v-if="appStore.skinProfile?.active_skin_data_url && appStore.skinProfile.active_skin_data_url === item.data_url"
                    class="pigment-secondary-pill inline-flex items-center gap-1 rounded-lg px-2.5 py-1 text-[11px] font-semibold"
                  >
                    <Check class="h-3 w-3" />
                    {{ tr('当前皮肤', 'Active') }}
                  </span>
                  <button
                    v-else
                    class="btn-secondary px-2.5 py-1 text-[11px]"
                    :disabled="skinBusy"
                    @click="applyWardrobeSkin(item.id)"
                  >
                    <Loader2 v-if="applyingWardrobeId === item.id" class="h-3 w-3 animate-spin" />
                    {{ applyingWardrobeId === item.id ? tr('应用中...', 'Applying...') : tr('应用', 'Apply') }}
                  </button>
                  <button class="rounded-lg p-1 text-faint hover:bg-clay-500/15 hover:text-clay-600" @click="deleteWardrobeSkin(item.id)">
                    <Trash2 class="h-3.5 w-3.5" />
                  </button>
                </div>
              </div>
            </div>
            <div v-else class="py-6 text-center text-xs text-muted">
              {{ tr('衣柜为空，可导入常用皮肤 .png 随时一键切换。', 'Wardrobe is empty. Import .png skins for quick switching.') }}
            </div>
          </div>
        </div>

        <div v-else class="mt-3 text-xs text-muted">
          {{ tr('登录正版 Microsoft 账号后即可预览并更换皮肤与披风。', 'Sign in with a Microsoft account to manage skins and capes.') }}
        </div>
      </section>

      <!-- 5. Language & Download Engine -->
      <div v-show="appStore.settingsSubTab === 'game'" class="grid grid-cols-1 gap-4 xl:grid-cols-2">
        <section class="card space-y-4 p-5">
          <h2 class="text-sm font-semibold">{{ tr('界面语言', 'Interface Language') }}</h2>
          <div class="grid grid-cols-3 gap-2">
            <button
              v-for="opt in [
                { id: 'auto', label: tr('跟随系统', 'Auto') },
                { id: 'zh', label: '简体中文' },
                { id: 'en', label: 'English' },
              ]"
              :key="opt.id"
              class="rounded-xl border py-2.5 text-xs font-medium transition"
              :class="
                appStore.config?.language === opt.id
                  ? 'pigment-pill-active border-[color:var(--pigment-primary-deep)]'
                  : 'border-[color:var(--glass-border-outer)] bg-[color:var(--glass-well)] text-muted'
              "
              @click="setLanguage(opt.id as 'auto' | 'zh' | 'en')"
            >
              {{ opt.label }}
            </button>
          </div>
          <p class="text-xs leading-relaxed text-muted">
            {{ tr('语言设置直接同步写入全局 config.toml，与 WML CLI 共享。', 'Language is synced with global config.toml and shared with the WML CLI.') }}
          </p>
        </section>

        <section class="card space-y-3 p-5">
          <div class="flex items-center justify-between">
            <h2 class="text-sm font-semibold">{{ tr('下载引擎调优', 'Download Engine') }}</h2>
            <button class="btn-primary py-1.5 text-xs" :disabled="savingCfg" @click="saveDownloadConfig">
              {{ savingCfg ? tr('保存中...', 'Saving...') : tr('保存', 'Save') }}
            </button>
          </div>

          <div class="grid grid-cols-2 gap-3 text-xs">
            <div>
              <label class="mb-1 block text-muted">{{ tr('最大并发数 (1-64)', 'Concurrency (1-64)') }}</label>
              <input v-model.number="dlConcurrency" type="number" min="1" max="64" class="input-base font-mono" />
            </div>
            <div>
              <label class="mb-1 block text-muted">{{ tr('进度槽位 (1-10)', 'Progress Slots (1-10)') }}</label>
              <input v-model.number="dlSlots" type="number" min="1" max="10" class="input-base font-mono" />
            </div>
            <div>
              <label class="mb-1 block text-muted">{{ tr('连接超时 (秒)', 'Connect Timeout (s)') }}</label>
              <input v-model.number="dlConnectTimeout" type="number" min="3" max="120" class="input-base font-mono" />
            </div>
            <div>
              <label class="mb-1 block text-muted">{{ tr('读取空闲超时 (秒)', 'Read Timeout (s)') }}</label>
              <input v-model.number="dlReadTimeout" type="number" min="5" max="300" class="input-base font-mono" />
            </div>
            <div class="col-span-2">
              <label class="mb-1 block text-muted">{{ tr('单文件重试次数 (0-10)', 'Retries per File (0-10)') }}</label>
              <input v-model.number="dlRetries" type="number" min="0" max="10" class="input-base font-mono" />
            </div>
          </div>
        </section>
      </div>

      <!-- 6. Global Default Directories -->
      <section v-if="appStore.paths" v-show="appStore.settingsSubTab === 'game'" class="card space-y-3 p-5">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h2 class="text-sm font-semibold">{{ tr('默认文件夹管理（全局）', 'Default Directories (Global)') }}</h2>
            <p class="mt-0.5 text-xs text-muted">
              {{ tr('管理全局默认游戏数据目录；单个实例的独立文件夹可在「实例 → 概览与设置」中单独查看、打开与修改', 'Manage global default folders; per-instance folders can be viewed, opened, and customized inside each Instance') }}
            </p>
          </div>
          <div class="flex flex-wrap items-center gap-2">
            <button class="btn-secondary text-xs" @click="pickDefaultDataDir">
              <FolderOpen class="h-3.5 w-3.5 pigment-text" />
              {{ tr('更改默认数据目录', 'Change Data Folder') }}
            </button>
            <button
              v-if="appStore.config?.data_dir"
              class="btn-secondary text-xs"
              @click="resetDefaultDataDir"
            >
              <RotateCcw class="h-3.5 w-3.5" />
              {{ tr('恢复默认目录', 'Reset Default') }}
            </button>
          </div>
        </div>
        <div class="grid grid-cols-[repeat(auto-fill,minmax(260px,1fr))] gap-2.5">
          <div
            v-for="item in [
              { label: tr('游戏数据目录', 'Data Directory'), path: appStore.paths.data_dir },
              { label: tr('实例目录', 'Instances Directory'), path: appStore.paths.versions_dir },
              { label: tr('配置目录', 'Config Directory'), path: appStore.paths.config_dir },
              { label: tr('日志目录', 'Logs Directory'), path: appStore.paths.logs_dir },
              { label: tr('皮肤衣柜目录', 'Skins Directory'), path: appStore.paths.skins_dir },
              { label: tr('托管 Java 目录', 'Managed Runtimes'), path: appStore.paths.runtimes_dir },
            ]"
            :key="item.label"
            class="card-subtle flex items-center justify-between gap-2 px-3.5 py-2.5"
          >
            <div class="min-w-0">
              <div class="text-xs font-semibold">{{ item.label }}</div>
              <div class="truncate font-mono text-[11px] text-faint" :title="item.path">{{ item.path }}</div>
            </div>
            <button class="btn-secondary shrink-0 px-2.5 py-1.5 text-xs" @click="openFolder(item.path)">
              <FolderOpen class="h-3.5 w-3.5 pigment-accent-text" />
            </button>
          </div>
        </div>
      </section>
      <!-- 7. Java Runtimes (Cached + Manual Refresh + Cancelable Download) & Environment Doctor -->
      <template v-if="appStore.settingsSubTab === 'java'">
        <section class="card space-y-4 p-5">
          <div class="flex flex-wrap items-center justify-between gap-3">
            <div class="min-w-0">
              <h2 class="flex items-center gap-2 text-sm font-semibold">
                <Coffee class="h-4 w-4 pigment-text" />
                {{ tr('Java 运行时管理（支持一键安装 Mojang 官方 Java）', 'Java Runtime Manager') }}
              </h2>
              <div class="mt-0.5 text-xs text-muted">
                {{ tr('当前全局默认策略：', 'Global selection: ') }}
                <span class="pigment-text font-mono font-semibold">{{ defaultJavaSelection }}</span>
                <span class="ml-2 text-[11px] text-faint">
                  {{ tr('（检测结果已缓存，安装新 JDK 后可点击右侧重新扫描）', '(Cached scan; click refresh after installing external JDKs)') }}
                </span>
              </div>
            </div>

            <div class="flex flex-wrap items-center gap-2">
              <button
                v-for="ver in ['8', '17', '21', '25']"
                :key="ver"
                class="btn-secondary text-xs"
                :disabled="javaInstalling !== null"
                @click="installJava(ver)"
              >
                <Loader2 v-if="javaInstalling === ver" class="h-3.5 w-3.5 animate-spin pigment-text" />
                <Download v-else class="h-3.5 w-3.5 pigment-secondary-text" />
                Java {{ ver }}
              </button>
              <button
                v-if="javaInstalling !== null"
                class="btn-danger text-xs"
                @click="cancelJavaInstall"
              >
                <Square class="h-3 w-3 fill-current" />
                {{ tr('终止下载', 'Cancel') }}
              </button>
              <button class="btn-secondary text-xs" @click="setDefaultJava('auto')">
                {{ tr('恢复 auto', 'Reset auto') }}
              </button>
              <button
                class="btn-secondary px-2.5 text-xs"
                :disabled="javaLoading"
                :title="tr('重新扫描本机与托管 Java', 'Re-scan local & managed Java')"
                @click="loadJava(true)"
              >
                <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': javaLoading }" />
                {{ tr('重新扫描', 'Rescan') }}
              </button>
            </div>
          </div>

          <div class="card-subtle divide-y divide-[color:var(--glass-border-outer)] overflow-hidden">
            <div v-if="javaLoading && runtimes.length === 0" class="flex items-center justify-center gap-2 p-8 text-xs text-muted">
              <Loader2 class="h-4 w-4 animate-spin pigment-text" />
              {{ tr('正在扫描本机与托管 Java 运行时...', 'Scanning local & managed Java runtimes...') }}
            </div>

            <div
              v-for="j in runtimes"
              :key="j.path"
              class="flex flex-wrap items-center justify-between gap-3 px-4 py-3"
            >
              <div class="min-w-0 flex-1">
                <div class="flex flex-wrap items-center gap-2">
                  <span class="font-mono text-sm font-semibold">Java {{ j.major_version }}</span>
                  <span
                    class="rounded-md px-2 py-0.5 text-[10px] font-semibold uppercase"
                    :class="j.source === 'managed' ? 'pigment-secondary-pill' : 'pigment-pill'"
                  >
                    {{ j.source === 'managed' ? tr('WML 托管', 'Managed') : tr('本机系统', 'System') }}
                  </span>
                  <span v-if="j.component" class="font-mono text-[11px] text-faint">
                    {{ j.component }}
                  </span>
                </div>
                <div class="mt-0.5 truncate font-mono text-[11px] text-muted" :title="j.path">
                  {{ j.path }}
                </div>
              </div>

              <div class="flex shrink-0 items-center gap-2">
                <button class="btn-secondary text-xs" @click="setDefaultJava(j.path)">
                  {{ tr('设为默认', 'Use Default') }}
                </button>
                <button
                  v-if="j.source === 'managed' && j.component"
                  class="btn-danger px-2.5 py-1.5 text-xs"
                  @click="removeJava(j.component)"
                >
                  <Trash2 class="h-3.5 w-3.5" />
                </button>
              </div>
            </div>

            <div v-if="!javaLoading && runtimes.length === 0" class="p-8 text-center text-xs text-muted">
              {{ tr('未探测到可用 Java，请点击上方按钮安装官方 Java 运行时。', 'No Java runtimes detected. Install an official runtime above.') }}
            </div>
          </div>
        </section>

        <section class="card space-y-4 p-5">
          <div class="flex flex-wrap items-center justify-between gap-3">
            <div class="flex items-center gap-3">
              <div
                class="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl"
                :class="doctorReport?.healthy ? 'pigment-secondary-pill' : 'pigment-accent-pill'"
              >
                <CheckCircle2 v-if="doctorReport?.healthy" class="h-5 w-5" />
                <TriangleAlert v-else class="h-5 w-5" />
              </div>
              <div>
                <div class="flex items-center gap-2 text-sm font-semibold">
                  <Activity class="h-4 w-4 pigment-text" />
                  {{
                    doctorLoading && !doctorReport
                      ? tr('正在运行环境体检...', 'Running diagnostics...')
                      : doctorReport?.healthy
                        ? tr('启动器环境健康', 'Launcher Environment Healthy')
                        : tr('检测到需要关注的环境项', 'Some checks need attention')
                  }}
                </div>
                <div v-if="doctorReport" class="mt-0.5 font-mono text-xs text-muted">
                  PASS {{ doctorReport.passed }} · WARN {{ doctorReport.warnings }} · FAIL {{ doctorReport.failures }}
                </div>
              </div>
            </div>
            <button class="btn-secondary text-xs" :disabled="doctorLoading" @click="runDoctorCheck">
              <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': doctorLoading }" />
              {{ tr('重新体检', 'Re-run') }}
            </button>
          </div>

          <div v-if="doctorReport" class="grid grid-cols-[repeat(auto-fill,minmax(260px,1fr))] gap-3">
            <div
              v-for="check in doctorReport.checks"
              :key="check.id"
              class="card-subtle flex items-start gap-3 p-3.5"
            >
              <CheckCircle2 v-if="check.status === 'pass'" class="mt-0.5 h-4 w-4 shrink-0 text-sage-500" />
              <TriangleAlert v-else-if="check.status === 'warn'" class="mt-0.5 h-4 w-4 shrink-0 text-ochre-500" />
              <XCircle v-else class="mt-0.5 h-4 w-4 shrink-0 text-clay-500" />
              <div class="min-w-0 flex-1">
                <div class="text-xs font-semibold">{{ doctorLabel(check.id) }}</div>
                <div class="mt-1 break-all font-mono text-[11px] text-muted">
                  {{ check.value }}
                </div>
              </div>
            </div>
          </div>
        </section>
      </template>

      <!-- 8. Feedback & Diagnostics Support -->
      <template v-if="appStore.settingsSubTab === 'feedback'">
        <section class="card relief-surface space-y-4 p-5">
          <div>
            <h2 class="flex items-center gap-2 text-sm font-semibold">
              <MessageSquare class="h-4 w-4 pigment-text" />
              {{ tr('问题反馈与功能建议', 'Feedback & Community Support') }}
            </h2>
            <p class="mt-0.5 text-xs text-muted">
              {{ tr('遇到启动异常、界面 Bug 或有新功能想法，欢迎通过 GitHub 提交反馈，我们会优先跟进修复。', 'Report bugs, suggest new features, or browse release notes on GitHub.') }}
            </p>
          </div>

          <div class="grid grid-cols-1 gap-3 md:grid-cols-2">
            <button
              type="button"
              class="card-subtle group flex items-start justify-between gap-3 p-4 text-left transition hover:border-[color:var(--pigment-primary-border)]"
              @click="openBugReportUrl"
            >
              <div class="flex items-start gap-3">
                <div class="mc-slot flex h-10 w-10 shrink-0 items-center justify-center text-clay-600">
                  <Bug class="h-5 w-5" />
                </div>
                <div>
                  <div class="text-sm font-semibold">{{ tr('提交 Bug 反馈', 'Report a Bug') }}</div>
                  <div class="mt-0.5 text-xs text-muted">
                    {{ tr('自动预填当前版本号与系统信息，直达 GitHub Issue 页面', 'Opens a pre-filled GitHub bug report with your WML version & platform') }}
                  </div>
                </div>
              </div>
              <ExternalLink class="mt-1 h-4 w-4 shrink-0 text-faint transition group-hover:translate-x-0.5" />
            </button>

            <button
              type="button"
              class="card-subtle group flex items-start justify-between gap-3 p-4 text-left transition hover:border-[color:var(--pigment-primary-border)]"
              @click="openFeatureRequestUrl"
            >
              <div class="flex items-start gap-3">
                <div class="mc-slot flex h-10 w-10 shrink-0 items-center justify-center text-ochre-600">
                  <Lightbulb class="h-5 w-5" />
                </div>
                <div>
                  <div class="text-sm font-semibold">{{ tr('功能建议与改进', 'Request a Feature') }}</div>
                  <div class="mt-0.5 text-xs text-muted">
                    {{ tr('分享你希望 WML 支持的新功能、UI 体验或模组管理优化', 'Share ideas for new features, UI improvements, or mod workflows') }}
                  </div>
                </div>
              </div>
              <ExternalLink class="mt-1 h-4 w-4 shrink-0 text-faint transition group-hover:translate-x-0.5" />
            </button>

            <button
              type="button"
              class="card-subtle group flex items-start justify-between gap-3 p-4 text-left transition hover:border-[color:var(--pigment-primary-border)]"
              @click="openFolder(`${REPO_URL}/releases`)"
            >
              <div class="flex items-start gap-3">
                <div class="mc-slot flex h-10 w-10 shrink-0 items-center justify-center pigment-secondary-text">
                  <Tag class="h-5 w-5" />
                </div>
                <div>
                  <div class="text-sm font-semibold">{{ tr('查看版本发布与更新日志', 'Releases & Changelog') }}</div>
                  <div class="mt-0.5 text-xs text-muted">
                    {{ tr(`当前运行版本 v${appStore.version}，前往查看最新 CLI / GUI 发布版`, `Running v${appStore.version} — check latest CLI & GUI releases`) }}
                  </div>
                </div>
              </div>
              <ExternalLink class="mt-1 h-4 w-4 shrink-0 text-faint transition group-hover:translate-x-0.5" />
            </button>

            <button
              type="button"
              class="card-subtle group flex items-start justify-between gap-3 p-4 text-left transition hover:border-[color:var(--pigment-primary-border)]"
              @click="openFolder(REPO_URL)"
            >
              <div class="flex items-start gap-3">
                <div class="mc-slot flex h-10 w-10 shrink-0 items-center justify-center pigment-text">
                  <Sparkles class="h-5 w-5" />
                </div>
                <div>
                  <div class="text-sm font-semibold">{{ tr('开源仓库主页', 'GitHub Repository') }}</div>
                  <div class="mt-0.5 font-mono text-[11px] text-muted">
                    github.com/WhiteBaiYi/wml
                  </div>
                </div>
              </div>
              <ExternalLink class="mt-1 h-4 w-4 shrink-0 text-faint transition group-hover:translate-x-0.5" />
            </button>
          </div>
        </section>

        <section class="card space-y-3.5 p-5">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h2 class="text-sm font-semibold">{{ tr('反馈附带诊断信息（已自动脱敏）', 'Diagnostic Info for Feedback (Sanitized)') }}</h2>
              <p class="mt-0.5 text-xs text-muted">
                {{ tr('不会包含任何登录令牌、密码或敏感凭据，提交 Bug 时附上可极大加快定位速度。', 'Contains zero tokens or secrets. Attaching this helps diagnose issues much faster.') }}
              </p>
            </div>
            <div class="flex flex-wrap items-center gap-2">
              <button class="btn-secondary text-xs" @click="copyEnvSummary">
                <Check v-if="copiedEnvSummary" class="h-3.5 w-3.5 text-sage-600" />
                <Copy v-else class="h-3.5 w-3.5" />
                {{ copiedEnvSummary ? tr('已复制', 'Copied') : tr('复制环境摘要', 'Copy Summary') }}
              </button>
              <button class="btn-primary text-xs" :disabled="exportingFeedbackBundle" @click="exportFeedbackDiagnostics">
                <Archive class="h-3.5 w-3.5" />
                {{ exportingFeedbackBundle ? tr('导出中...', 'Exporting...') : tr('导出脱敏诊断包 (.zip)', 'Export Diagnostics (.zip)') }}
              </button>
            </div>
          </div>

          <pre class="card-subtle select-text overflow-x-auto p-3.5 font-mono text-xs leading-relaxed text-muted">{{ envSummaryText }}</pre>
        </section>
      </template>
    </div>
  </div>
</template>
