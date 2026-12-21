<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { getCurrentWindow } from '@tauri-apps/api/window'
import {
  AlertTriangle,
  Box,
  CheckCircle2,
  ChevronRight,
  Compass,
  Copy,
  Info,
  Minus,
  PanelLeftClose,
  PanelLeftOpen,
  Settings,
  ShieldCheck,
  Square,
  X,
  XCircle,
} from 'lucide-vue-next'
import ShowcaseView from './views/ShowcaseView.vue'
import HomeView from './views/HomeView.vue'
import InstancesView from './views/InstancesView.vue'
import SettingsView from './views/SettingsView.vue'
import DownloadDrawer from './components/DownloadDrawer.vue'
import LaunchPreflightModal from './components/LaunchPreflightModal.vue'
import ModpackDropModal from './components/ModpackDropModal.vue'
import SkinAvatar2D from './components/SkinAvatar2D.vue'
import McBlockIcon from './components/McBlockIcon.vue'
import appIconUrl from './assets/app-icon.png'
import { api, extractErrorMessage, type Instance } from './lib/api'
import {
  appStore,
  extractFromVideoFrame,
  initAppListeners,
  openInstanceLogs,
  openSettingsSection,
  pushToast,
  toggleSidebar,
  type NavTab,
} from './lib/state'
import { tr } from './lib/i18n'

const draggingOver = ref(false)
const isMaximized = ref(false)
const bgVideoRef = ref<HTMLVideoElement | null>(null)
let unlistenDrag: (() => void) | null = null
let unlistenResize: (() => void) | null = null
let videoSampleTimer: ReturnType<typeof setInterval> | null = null
let videoTickCount = 0

function onVideoLoaded() {
  if (!bgVideoRef.value) return
  if (appStore.videoPaused) {
    bgVideoRef.value.pause()
  } else {
    bgVideoRef.value.play().catch(() => {})
  }
  extractFromVideoFrame(bgVideoRef.value, true)
  startVideoSampler()
}

function startVideoSampler() {
  stopVideoSampler()
  videoTickCount = 0
  videoSampleTimer = setInterval(() => {
    const v = bgVideoRef.value
    if (!v || appStore.backgroundKind !== 'video' || !appStore.liveVideoPalette || appStore.videoPaused) return
    videoTickCount++
    extractFromVideoFrame(v, videoTickCount % 3 === 0)
  }, 2200)
}

function stopVideoSampler() {
  if (videoSampleTimer) {
    clearInterval(videoSampleTimer)
    videoSampleTimer = null
  }
}

watch(
  () => appStore.videoPaused,
  (paused) => {
    const v = bgVideoRef.value
    if (!v) return
    if (paused) v.pause()
    else v.play().catch(() => {})
  },
)

watch(
  () => appStore.backgroundKind,
  (kind) => {
    if (kind !== 'video') stopVideoSampler()
  },
)

const MODPACK_EXTS = ['.mrpack', '.zip', '.tar.gz', '.tgz', '.7z']

function isModpackFile(path: string): boolean {
  const lower = path.toLowerCase()
  return MODPACK_EXTS.some((ext) => lower.endsWith(ext))
}

const currentAccount = computed(
  () => appStore.accounts.find((a) => a.username === appStore.selectedAccount) ?? appStore.accounts[0] ?? null,
)

const activeInstance = computed<Instance | null>(() => {
  if (appStore.instances.length === 0) return null
  if (appStore.selectedInstance) {
    const found = appStore.instances.find((i) => i.name === appStore.selectedInstance)
    if (found) return found
  }
  return appStore.instances[0]
})

const currentTabLabel = computed(() => {
  switch (appStore.activeTab) {
    case 'showcase':
      return tr('看台', 'Showcase')
    case 'home':
      return tr('启动台', 'Home')
    case 'instances':
      return appStore.selectedInstanceDetail
        ? `${tr('实例', 'Instances')} / ${appStore.selectedInstanceDetail}`
        : tr('实例', 'Instances')
    default:
      return tr('设置', 'Settings')
  }
})

async function syncMaximized() {
  try {
    isMaximized.value = await getCurrentWindow().isMaximized()
  } catch {
    // ignore outside Tauri
  }
}

async function winMinimize() {
  try {
    await getCurrentWindow().minimize()
  } catch {
    // ignore
  }
}

async function winToggleMaximize() {
  try {
    await getCurrentWindow().toggleMaximize()
    await syncMaximized()
  } catch {
    // ignore
  }
}

async function winClose() {
  try {
    await getCurrentWindow().close()
  } catch {
    // ignore
  }
}

function openActiveInstanceSettings() {
  if (activeInstance.value) {
    appStore.selectedInstanceDetail = activeInstance.value.name
    appStore.instanceDetailTab = 'overview'
  }
  appStore.activeTab = 'instances'
}

function switchTab(id: NavTab) {
  appStore.activeTab = id
  appStore.selectedInstanceDetail = null
}

function returnToShowcase() {
  appStore.activeTab = appStore.activeTab === 'showcase' ? 'home' : 'showcase'
}

onMounted(async () => {
  await initAppListeners()
  await syncMaximized()

  try {
    unlistenResize = await getCurrentWindow().onResized(() => {
      syncMaximized()
    })
  } catch {
    // ignore
  }

  try {
    unlistenDrag = await getCurrentWebview().onDragDropEvent(async (event) => {
      if (event.payload.type === 'enter' || event.payload.type === 'over') {
        draggingOver.value = true
      } else if (event.payload.type === 'leave') {
        draggingOver.value = false
      } else if (event.payload.type === 'drop') {
        draggingOver.value = false
        const paths = event.payload.paths
        if (!paths || paths.length === 0) return

        const modpack = paths.find(isModpackFile)
        if (modpack) {
          appStore.droppedModpackPath = modpack
          return
        }

        const jars = paths.filter((p) => p.toLowerCase().endsWith('.jar'))
        if (jars.length > 0) {
          const target = appStore.selectedInstanceDetail ?? appStore.selectedInstance
          if (!target) {
            pushToast('warn', tr('请先安装或选择一个实例后再拖入 Mod .jar', 'Select an instance before dropping .jar mods'))
            return
          }
          try {
            await api.modAdd(target, jars, true)
            pushToast(
              'success',
              tr(`已向实例「${target}」导入 ${jars.length} 个本地 Mod`, `Imported ${jars.length} mod(s) into '${target}'`),
            )
          } catch (err) {
            pushToast('error', extractErrorMessage(err))
          }
        }
      }
    })
  } catch {
    // ignore
  }
})

onUnmounted(() => {
  unlistenDrag?.()
  unlistenResize?.()
  stopVideoSampler()
})
</script>

<template>
  <div
    class="iris-wallpaper flex h-screen w-screen flex-col overflow-hidden select-none"
    :style="
      appStore.backgroundKind === 'video'
        ? {}
        : { backgroundImage: `url(${appStore.backgroundUrl})` }
    "
  >
    <!-- Live Video Wallpaper Layer (streamed via wmlbg:// with live frame color extraction) -->
    <video
      v-if="appStore.backgroundKind === 'video'"
      ref="bgVideoRef"
      :key="appStore.backgroundUrl"
      :src="appStore.backgroundUrl"
      class="iris-video-layer"
      autoplay
      loop
      muted
      playsinline
      crossorigin="anonymous"
      @loadeddata="onVideoLoaded"
    />
    <!-- Integrated Borderless Liquid Glass Titlebar -->
    <header
      class="liquid-titlebar relative z-10 flex h-10 shrink-0 items-center justify-between pl-3 pr-1.5"
      data-tauri-drag-region
      @dblclick="winToggleMaximize"
    >
      <div class="flex min-w-0 items-center gap-2" data-tauri-drag-region>
        <button
          type="button"
          class="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg text-muted transition hover:bg-black/8 hover:text-[color:var(--text-primary)]"
          :title="appStore.sidebarCollapsed ? tr('展开侧边栏', 'Expand Sidebar') : tr('折叠侧边栏', 'Collapse Sidebar')"
          @click.stop="toggleSidebar"
          @dblclick.stop
        >
          <PanelLeftOpen v-if="appStore.sidebarCollapsed" class="h-4 w-4" />
          <PanelLeftClose v-else class="h-4 w-4" />
        </button>
        <button
          type="button"
          class="flex items-center gap-2 rounded-lg px-1.5 py-0.5 transition hover:bg-black/6"
          :title="appStore.activeTab === 'showcase' ? tr('返回启动台', 'Back to Launchpad') : tr('返回顶层看台', 'Return to Top Showcase')"
          @click.stop="returnToShowcase"
          @dblclick.stop
        >
          <img
            :src="appIconUrl"
            alt="WML"
            class="h-6 w-6 shrink-0 rounded-md object-contain drop-shadow-sm"
          />
          <span class="glass-title text-[13px] tracking-tight">WML</span>
        </button>
        <span class="pigment-pill rounded-md px-1.5 py-0.5 font-mono text-[10px] font-semibold pointer-events-none">
          v{{ appStore.version }}
        </span>
        <span class="text-faint pointer-events-none">/</span>
        <span class="glass-text truncate text-xs font-medium text-muted pointer-events-none">
          {{ currentTabLabel }}
        </span>
      </div>

      <!-- Integrated 3 Window Controls (Minimize / Maximize / Close) -->
      <div class="flex shrink-0 items-center gap-1" @dblclick.stop>
        <button
          type="button"
          class="flex h-7 w-8 items-center justify-center rounded-lg text-muted transition hover:bg-black/8 hover:text-[color:var(--text-primary)]"
          :title="tr('最小化', 'Minimize')"
          @click="winMinimize"
        >
          <Minus class="h-3.5 w-3.5" />
        </button>
        <button
          type="button"
          class="flex h-7 w-8 items-center justify-center rounded-lg text-muted transition hover:bg-black/8 hover:text-[color:var(--text-primary)]"
          :title="isMaximized ? tr('还原窗口', 'Restore') : tr('最大化', 'Maximize')"
          @click="winToggleMaximize"
        >
          <Copy v-if="isMaximized" class="h-3 w-3" />
          <Square v-else class="h-3 w-3" />
        </button>
        <button
          type="button"
          class="flex h-7 w-8 items-center justify-center rounded-lg text-muted transition hover:bg-clay-500 hover:text-linen-50"
          :title="tr('关闭', 'Close')"
          @click="winClose"
        >
          <X class="h-4 w-4" />
        </button>
      </div>
    </header>

    <!-- Main Body: Collapsible HMCL Liquid Glass Sidebar + Fluid Viewport -->
    <div class="relative z-10 flex min-h-0 flex-1 overflow-hidden">
      <aside
        v-if="!appStore.sidebarCollapsed"
        class="liquid-sidebar relief-surface flex w-[clamp(192px,20vw,236px)] shrink-0 flex-col justify-between overflow-y-auto p-3"
      >
        <div class="space-y-4">
          <!-- HMCL Top-Left Player Account Plaque -->
          <button
            type="button"
            class="card group flex w-full items-center gap-2.5 !rounded-2xl p-2.5 text-left hover:bg-white/85"
            @click="openSettingsSection('account')"
          >
            <div class="mc-slot shrink-0">
              <SkinAvatar2D :src="appStore.skinProfile?.active_skin_data_url" :size="40" rounded="rounded-md" />
            </div>
            <div class="min-w-0 flex-1">
              <div class="flex items-center gap-1">
                <span class="truncate text-[13px] font-semibold tracking-tight">
                  {{ currentAccount ? currentAccount.username : tr('未登录账号', 'Sign In') }}
                </span>
                <ShieldCheck
                  v-if="currentAccount?.ownership_verified"
                  class="h-3.5 w-3.5 shrink-0 text-sage-500"
                />
              </div>
              <div class="mt-0.5 truncate text-[11px] text-faint">
                {{
                  currentAccount
                    ? tr('Microsoft 正版', 'Microsoft')
                    : tr('点击正版登录', 'Click to sign in')
                }}
              </div>
            </div>
            <ChevronRight class="h-3.5 w-3.5 shrink-0 text-faint transition group-hover:translate-x-0.5" />
          </button>

          <!-- HMCL Section 1: GAME -->
          <div class="space-y-1.5">
            <div class="glass-kicker px-2">{{ tr('游戏 · Game', 'Game') }}</div>

            <button
              v-if="activeInstance"
              type="button"
              class="card-subtle group flex w-full items-center gap-2.5 px-2.5 py-2 text-left transition hover:border-iris-500/40"
              @click="openActiveInstanceSettings"
            >
              <div class="mc-slot shrink-0 !rounded-lg !p-0.5">
                <McBlockIcon :kind="activeInstance.loader" :size="26" />
              </div>
              <div class="min-w-0 flex-1">
                <div class="truncate text-xs font-semibold">{{ activeInstance.name }}</div>
                <div class="truncate font-mono text-[10px] text-faint">
                  {{ activeInstance.minecraft_version }} · <span class="capitalize">{{ activeInstance.loader }}</span>
                </div>
              </div>
              <ChevronRight class="h-3.5 w-3.5 shrink-0 text-faint group-hover:translate-x-0.5" />
            </button>

            <button
              type="button"
              class="flex w-full items-center gap-2.5 rounded-xl px-3 py-2 text-left text-[13px] font-medium transition"
              :class="
                appStore.activeTab === 'home'
                  ? 'btn-primary !justify-start !py-2 !text-[13px]'
                  : 'glass-text text-muted hover:bg-white/45 hover:text-[color:var(--text-primary)]'
              "
              @click="switchTab('home')"
            >
              <Compass class="h-4 w-4 shrink-0" />
              <span class="truncate">{{ tr('启动台', 'Home') }}</span>
            </button>

            <button
              type="button"
              class="flex w-full items-center justify-between gap-2 rounded-xl px-3 py-2 text-left text-[13px] font-medium transition"
              :class="
                appStore.activeTab === 'instances'
                  ? 'btn-primary !justify-between !py-2 !text-[13px]'
                  : 'glass-text text-muted hover:bg-white/60 hover:text-[color:var(--text-primary)]'
              "
              @click="switchTab('instances')"
            >
              <span class="flex min-w-0 items-center gap-2.5">
                <Box class="h-4 w-4 shrink-0" />
                <span class="truncate">{{ tr('实例', 'Instances') }}</span>
              </span>
              <span
                class="flex shrink-0 items-center gap-1.5"
              >
                <span
                  v-if="appStore.runningGame.running"
                  class="h-2 w-2 animate-pulse rounded-full bg-sage-500"
                />
                <span
                  class="rounded-md px-1.5 py-0.5 font-mono text-[10px]"
                  :class="appStore.activeTab === 'instances' ? 'bg-white/20 text-white' : 'bg-black/8 text-muted'"
                >
                  {{ appStore.instances.length }}
                </span>
              </span>
            </button>
          </div>

          <!-- HMCL Section 2: LAUNCHER -->
          <div class="space-y-1.5">
            <div class="glass-kicker px-2">{{ tr('启动器 · Launcher', 'Launcher') }}</div>

            <button
              type="button"
              class="flex w-full items-center gap-2.5 rounded-xl px-3 py-2 text-left text-[13px] font-medium transition"
              :class="
                appStore.activeTab === 'settings'
                  ? 'btn-primary !justify-start !py-2 !text-[13px]'
                  : 'glass-text text-muted hover:bg-white/60 hover:text-[color:var(--text-primary)]'
              "
              @click="switchTab('settings')"
            >
              <Settings class="h-4 w-4 shrink-0" />
              <span class="truncate">{{ tr('设置', 'Settings') }}</span>
            </button>
          </div>
        </div>

        <!-- Bottom Status Footer -->
        <div class="mt-4 space-y-2 pt-2">
          <button
            v-if="appStore.runningGame.running"
            type="button"
            class="card-subtle flex w-full items-center justify-between gap-2 px-2.5 py-2 text-left text-xs text-sage-600 transition hover:border-sage-500/40"
            :title="tr('点击查看运行实例的实时日志', 'View live game logs')"
            @click="openInstanceLogs()"
          >
            <span class="flex min-w-0 items-center gap-2">
              <span class="h-2 w-2 shrink-0 animate-pulse rounded-full bg-sage-500" />
              <span class="truncate font-semibold">{{ appStore.runningGame.instance }}</span>
            </span>
            <ChevronRight class="h-3.5 w-3.5 shrink-0 opacity-70" />
          </button>

          <div class="flex items-center justify-between px-1 font-mono text-[10px] text-faint">
            <span>{{ appStore.glassMode === 'md3' ? 'Material 3' : appStore.glassMode === 'clear' ? 'Liquid Clear' : 'Tinted Glass' }}</span>
            <span>{{ appStore.os }}/{{ appStore.arch }}</span>
          </div>
        </div>
      </aside>

      <!-- Fluid Responsive Content Area (pb-0 so scroll containers reach flush to window bottom without mid-air clipping) -->
      <main class="relative flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden px-4 pt-4 pb-0 sm:px-5 sm:pt-5 sm:pb-0">
        <ShowcaseView v-if="appStore.activeTab === 'showcase'" />
        <HomeView v-else-if="appStore.activeTab === 'home'" />
        <InstancesView v-else-if="appStore.activeTab === 'instances'" />
        <SettingsView v-else />
      </main>
    </div>

    <!-- Global Floating Overlays & Notifications (teleported to body so they NEVER affect flex layout) -->
    <Teleport to="body">
      <div
        v-if="draggingOver"
        class="pointer-events-none fixed inset-0 z-50 flex items-center justify-center bg-black/30 backdrop-blur-md"
      >
        <div class="card p-8 text-center">
          <img
            :src="appIconUrl"
            alt="WML"
            class="mx-auto mb-3 h-14 w-14 rounded-2xl object-contain drop-shadow-md"
          />
          <div class="glass-title text-base">
            {{ tr('松开鼠标导入整合包或模组', 'Drop to Import Modpack or Mod') }}
          </div>
          <div class="mt-1 font-mono text-xs text-muted">
            .mrpack · .zip · .tar.gz · .7z · .jar
          </div>
        </div>
      </div>

      <ModpackDropModal
        v-if="appStore.droppedModpackPath"
        :archive-path="appStore.droppedModpackPath"
        @close="appStore.droppedModpackPath = null"
      />

      <LaunchPreflightModal
        v-if="appStore.preflightReport"
        :report="appStore.preflightReport"
        @close="appStore.preflightReport = null"
      />

      <!-- Unified Bottom-Left Notifications & Download Progress Stack (Matches Active Liquid Glass / Tinted / MD3 Theme!) -->
      <div class="pointer-events-none fixed bottom-4 left-4 z-50 flex w-[380px] max-w-[calc(100vw-2rem)] flex-col gap-2.5">
        <div
          v-for="t in appStore.toasts"
          :key="t.id"
          class="card relief-surface glass-toast overflow-hidden"
        >
          <span
            class="glass-toast-bar"
            :class="{
              'bg-sage-500': t.kind === 'success',
              'bg-clay-500': t.kind === 'error',
              'bg-ochre-500': t.kind === 'warn',
              'bg-[color:var(--pigment-primary)]': t.kind === 'info',
            }"
          />
          <div class="flex min-w-0 flex-1 items-start gap-2.5 pl-1">
            <CheckCircle2 v-if="t.kind === 'success'" class="mt-0.5 h-4 w-4 shrink-0 text-sage-600" />
            <XCircle v-else-if="t.kind === 'error'" class="mt-0.5 h-4 w-4 shrink-0 text-clay-600" />
            <AlertTriangle v-else-if="t.kind === 'warn'" class="mt-0.5 h-4 w-4 shrink-0 text-ochre-600" />
            <Info v-else class="mt-0.5 h-4 w-4 shrink-0 pigment-text" />
            <span class="glass-text leading-relaxed font-semibold select-text">{{ t.text }}</span>
          </div>
          <button
            class="shrink-0 rounded-lg p-0.5 text-faint transition hover:bg-black/8 hover:text-[color:var(--text-primary)]"
            @click="appStore.toasts = appStore.toasts.filter((x) => x.id !== t.id)"
          >
            <X class="h-3.5 w-3.5" />
          </button>
        </div>

        <DownloadDrawer />
      </div>
    </Teleport>
  </div>
</template>
