<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import {
  ChevronUp,
  Clock,
  Cpu,
  FolderArchive,
  FolderOpen,
  Globe,
  Layers,
  Play,
  Plus,
  Server,
  Settings2,
  Square,
  Terminal,
} from 'lucide-vue-next'
import McBlockIcon from '../components/McBlockIcon.vue'
import NewInstanceModal from '../components/NewInstanceModal.vue'
import { api, extractErrorMessage, type Instance, type InstanceDetailData } from '../lib/api'
import { appStore, pushToast, refreshBootstrap } from '../lib/state'
import { tr } from '../lib/i18n'

const showNewModal = ref(false)
const showQuickPicker = ref(false)
const launching = ref(false)
const stopping = ref(false)
const activeDetail = ref<InstanceDetailData | null>(null)

const currentInstance = computed<Instance | null>(() => {
  if (appStore.instances.length === 0) return null
  if (appStore.selectedInstance) {
    const found = appStore.instances.find((i) => i.name === appStore.selectedInstance)
    if (found) return found
  }
  return appStore.instances[0]
})

const currentAccount = computed(() => {
  if (!appStore.selectedAccount) return null
  return appStore.accounts.find((a) => a.username === appStore.selectedAccount) ?? appStore.accounts[0] ?? null
})

const isCurrentRunning = computed(
  () => appStore.runningGame.running && appStore.runningGame.instance === currentInstance.value?.name,
)

const memPercent = computed(() => {
  const mb = activeDetail.value?.effective_max_memory_mb ?? appStore.config?.max_memory_mb ?? 4096
  return Math.min(100, Math.max(8, Math.round((mb / 16384) * 100)))
})

async function loadActiveDetail() {
  if (!currentInstance.value) {
    activeDetail.value = null
    return
  }
  try {
    activeDetail.value = await api.instInfo(currentInstance.value.name)
  } catch {
    activeDetail.value = null
  }
}

function formatLastPlayed(iso?: string): string {
  if (!iso) return tr('尚未游玩', 'Never played')
  try {
    const d = new Date(iso)
    if (Number.isNaN(d.getTime())) return iso
    return d.toLocaleString(undefined, {
      month: 'short',
      day: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
    })
  } catch {
    return iso
  }
}

async function selectInstance(inst: Instance) {
  showQuickPicker.value = false
  try {
    await api.instUse(inst.name)
    await refreshBootstrap()
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function launchOrStop() {
  if (appStore.runningGame.running) {
    stopping.value = true
    try {
      await api.instStop()
    } catch (err) {
      pushToast('error', extractErrorMessage(err))
    } finally {
      stopping.value = false
    }
    return
  }

  if (!currentInstance.value) {
    showNewModal.value = true
    return
  }
  if (!currentAccount.value) {
    pushToast('warn', tr('请先点击左侧账号卡片完成 Microsoft 正版登录', 'Please sign in with Microsoft first'))
    appStore.activeTab = 'settings'
    return
  }

  launching.value = true
  try {
    await api.instLaunch(currentInstance.value.name)
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    launching.value = false
  }
}

function openInstanceDetail(name: string) {
  appStore.selectedInstanceDetail = name
  appStore.activeTab = 'instances'
}

watch(() => currentInstance.value?.name, loadActiveDetail)
onMounted(loadActiveDetail)
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col gap-4">
    <!-- Top Adaptive Utility Strip -->
    <div class="card flex shrink-0 flex-wrap items-center justify-between gap-2 px-4 py-2.5">
      <div class="flex min-w-0 items-center gap-2.5">
        <span class="h-2 w-2 shrink-0 rounded-full bg-iris-500" />
        <span class="glass-title truncate text-sm">{{ tr('游戏启动台', 'Game Launchpad') }}</span>
      </div>

      <div class="flex shrink-0 items-center gap-2">
        <button class="btn-secondary !py-1.5 text-xs" @click="showNewModal = true">
          <Plus class="h-3.5 w-3.5 text-iris-500" />
          {{ tr('新建实例 / 整合包', 'New Instance') }}
        </button>
        <button
          v-if="appStore.runningGame.running"
          class="btn-secondary !py-1.5 text-xs"
          @click="appStore.activeTab = 'tools'"
        >
          <Terminal class="h-3.5 w-3.5 text-sage-500" />
          {{ tr('实时日志', 'Live Logs') }}
        </button>
      </div>
    </div>

    <!-- Scrollable Fluid Bento Body (auto-rows-max prevents card bottom clipping!) -->
    <div class="scroll-stage grid min-h-0 flex-1 auto-rows-max content-start items-start grid-cols-1 gap-4 overflow-y-auto pr-1 pb-4 xl:grid-cols-12">
      <!-- Active Instance Detail Spotlight Card -->
      <div class="card relief-surface flex flex-col justify-between p-5 xl:col-span-7">
        <div v-if="currentInstance" class="flex flex-1 flex-col justify-between gap-4">
          <div>
            <div class="flex flex-wrap items-start justify-between gap-3">
              <div class="flex min-w-0 items-center gap-3.5">
                <div class="mc-slot shrink-0">
                  <McBlockIcon :kind="currentInstance.loader" :size="46" />
                </div>
                <div class="min-w-0">
                  <div class="flex flex-wrap items-center gap-1.5">
                    <span class="rounded-md bg-black/8 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-muted">
                      #{{ currentInstance.id }}
                    </span>
                    <span class="pigment-pill rounded-md px-2 py-0.5 font-mono text-[11px] font-semibold">
                      MC {{ currentInstance.minecraft_version }}
                    </span>
                    <span class="pigment-accent-pill rounded-md px-2 py-0.5 font-mono text-[11px] font-semibold capitalize">
                      {{ currentInstance.loader }}
                      <template v-if="currentInstance.loader_version">
                        {{ currentInstance.loader_version }}
                      </template>
                    </span>
                  </div>
                  <h2 class="glass-title mt-1.5 truncate text-2xl">
                    {{ currentInstance.name }}
                  </h2>
                </div>
              </div>

              <button
                class="btn-secondary shrink-0 text-xs"
                @click="openInstanceDetail(currentInstance.name)"
              >
                <Settings2 class="h-3.5 w-3.5 text-iris-500" />
                {{ tr('实例管理', 'Manage') }}
              </button>
            </div>

            <!-- Adaptive 3-Stat Row -->
            <div class="mt-4 grid grid-cols-[repeat(auto-fit,minmax(120px,1fr))] gap-2.5">
              <button
                type="button"
                class="card-subtle flex items-center gap-2.5 p-3 text-left transition hover:border-iris-500/40"
                @click="openInstanceDetail(currentInstance.name)"
              >
                <Layers class="h-4 w-4 shrink-0 pigment-text" />
                <div class="min-w-0">
                  <div class="font-mono text-base font-semibold leading-none tabular-nums">
                    {{ activeDetail?.content.mods_enabled ?? 0 }}<span class="text-xs font-normal text-faint">/{{ activeDetail?.content.mods_total ?? 0 }}</span>
                  </div>
                  <div class="mt-1 truncate text-[11px] text-muted">{{ tr('已启用模组', 'Active Mods') }}</div>
                </div>
              </button>

              <button
                type="button"
                class="card-subtle flex items-center gap-2.5 p-3 text-left transition hover:border-iris-500/40"
                @click="openInstanceDetail(currentInstance.name)"
              >
                <Globe class="h-4 w-4 shrink-0 pigment-secondary-text" />
                <div class="min-w-0">
                  <div class="font-mono text-base font-semibold leading-none tabular-nums">
                    {{ activeDetail?.content.worlds ?? 0 }}
                  </div>
                  <div class="mt-1 truncate text-[11px] text-muted">{{ tr('单人世界', 'Worlds') }}</div>
                </div>
              </button>

              <button
                type="button"
                class="card-subtle flex items-center gap-2.5 p-3 text-left transition hover:border-iris-500/40"
                @click="openInstanceDetail(currentInstance.name)"
              >
                <Server class="h-4 w-4 shrink-0 pigment-accent-text" />
                <div class="min-w-0">
                  <div class="font-mono text-base font-semibold leading-none tabular-nums">
                    {{ activeDetail?.content.servers ?? 0 }}
                  </div>
                  <div class="mt-1 truncate text-[11px] text-muted">{{ tr('收藏服务器', 'Servers') }}</div>
                </div>
              </button>
            </div>

            <!-- Minecraft XP Memory Bar -->
            <div class="card-subtle mt-3.5 space-y-2 p-3.5">
              <div class="flex flex-wrap items-center justify-between gap-2 text-xs">
                <span class="inline-flex items-center gap-1.5 font-medium text-muted">
                  <Cpu class="h-3.5 w-3.5 text-sage-500" />
                  {{ tr('内存与运行环境', 'Memory & Runtime') }}
                </span>
                <span class="font-mono text-xs font-semibold tabular-nums">
                  {{ activeDetail?.effective_max_memory_mb ?? appStore.config?.max_memory_mb ?? 4096 }} MiB · Java {{ activeDetail?.effective_java ?? 'auto' }}
                </span>
              </div>
              <div class="mc-xp-track">
                <div class="mc-xp-fill" :style="{ width: `${memPercent}%` }" />
              </div>
            </div>
          </div>

          <div class="flex flex-wrap items-center justify-between gap-2 border-t border-[color:var(--glass-border-outer)] pt-3 text-xs text-muted">
            <span class="inline-flex items-center gap-1.5">
              <Clock class="h-3.5 w-3.5 text-faint" />
              {{ tr('上次游玩：', 'Last played: ') }}
              <span class="font-mono">{{ formatLastPlayed(currentInstance.last_played) }}</span>
            </span>
            <button
              v-if="activeDetail"
              class="inline-flex items-center gap-1 font-medium text-iris-600 hover:underline"
              @click="api.openPath(activeDetail.game_dir)"
            >
              <FolderOpen class="h-3.5 w-3.5" />
              {{ tr('打开游戏目录', 'Open Game Folder') }}
            </button>
          </div>
        </div>

        <div v-else class="flex flex-1 flex-col items-center justify-center gap-3 py-8 text-center">
          <div class="mc-slot">
            <McBlockIcon kind="vanilla" :size="48" />
          </div>
          <div class="glass-title text-lg">{{ tr('还没有安装任何实例', 'No Instances Yet') }}</div>
          <p class="max-w-sm text-xs text-muted">
            {{ tr('点击下方按钮安装官方 Minecraft 版本，或直接将整合包拖入窗口。', 'Install an official Minecraft version or drop a modpack archive onto this window.') }}
          </p>
          <button class="btn-primary text-xs" @click="showNewModal = true">
            <Plus class="h-4 w-4" />
            {{ tr('安装第一个实例', 'Install First Instance') }}
          </button>
        </div>
      </div>

      <!-- Right Column: Fluid Quick Instance Switcher -->
      <div class="card flex max-h-[420px] flex-col p-4 xl:col-span-5">
        <div class="mb-3 flex items-center justify-between gap-2">
          <span class="glass-kicker">
            {{ tr('全部实例 · 快速切换', 'Instances') }} ({{ appStore.instances.length }})
          </span>
          <button
            class="text-xs font-medium text-iris-600 hover:underline"
            @click="appStore.activeTab = 'instances'"
          >
            {{ tr('管理全部', 'Manage All') }} →
          </button>
        </div>

        <div v-if="appStore.instances.length > 0" class="min-h-0 flex-1 space-y-2 overflow-y-auto pr-0.5">
          <button
            v-for="inst in appStore.instances"
            :key="inst.name"
            type="button"
            class="flex w-full items-center gap-3 rounded-xl border px-3 py-2.5 text-left transition"
            :class="
              currentInstance?.name === inst.name
                ? 'border-iris-500/60 bg-iris-500/12'
                : 'border-[color:var(--glass-border-outer)] bg-[color:var(--glass-well)] hover:border-iris-500/40'
            "
            @click="selectInstance(inst)"
          >
            <div class="mc-slot shrink-0 !rounded-lg !p-0.5">
              <McBlockIcon :kind="inst.loader" :size="26" />
            </div>
            <div class="min-w-0 flex-1">
              <div class="truncate text-xs font-semibold">{{ inst.name }}</div>
              <div class="font-mono text-[10px] text-faint">
                MC {{ inst.minecraft_version }} · <span class="capitalize">{{ inst.loader }}</span>
              </div>
            </div>
            <span
              v-if="currentInstance?.name === inst.name"
              class="pigment-accent-pill shrink-0 rounded-md px-1.5 py-0.5 text-[10px] font-semibold"
            >
              {{ tr('当前', 'Active') }}
            </span>
          </button>
        </div>
        <div v-else class="flex flex-1 items-center justify-center text-xs text-muted">
          {{ tr('暂无本地实例', 'No local instances') }}
        </div>
      </div>
    </div>

    <!-- Dedicated Non-Overlapping HMCL Bottom Dock Bar -->
    <div class="relative flex shrink-0 flex-wrap items-center justify-between gap-3 pt-1 pb-4 sm:pb-5">
      <div class="card-subtle hidden items-center gap-2 px-3.5 py-2 text-xs text-muted md:flex">
        <FolderArchive class="h-4 w-4 shrink-0 text-ochre-600" />
        <span class="truncate">
          {{ tr('拖入 .mrpack / .zip / .tar.gz / .7z 整合包或 .jar 模组即可导入', 'Drop .mrpack / .zip / .tar.gz / .7z or .jar files to import') }}
        </span>
      </div>

      <!-- HMCL Right-Anchored 3D Beveled Launch Plaque + Floating Quick Picker -->
      <div class="relative ml-auto flex items-center gap-2">
        <div
          v-if="showQuickPicker && appStore.instances.length > 0"
          class="fixed inset-0 z-30"
          @click="showQuickPicker = false"
        />
        <div
          v-if="showQuickPicker && appStore.instances.length > 0"
          class="card absolute bottom-[calc(100%+10px)] right-0 z-40 w-72 overflow-hidden bg-[#fcfaf5]/95 p-2 shadow-2xl"
        >
          <div class="glass-kicker mb-1.5 px-2.5 pt-1">
            {{ tr('切换启动实例', 'Switch Launch Target') }}
          </div>
          <div class="max-h-56 space-y-1 overflow-y-auto">
            <button
              v-for="inst in appStore.instances"
              :key="inst.name"
              type="button"
              class="flex w-full items-center gap-2.5 rounded-xl px-2.5 py-2 text-left text-xs transition"
              :class="
                currentInstance?.name === inst.name
                  ? 'pigment-pill-active font-semibold'
                  : 'text-[color:var(--text-primary)] hover:bg-black/6'
              "
              @click="selectInstance(inst)"
            >
              <McBlockIcon :kind="inst.loader" :size="20" />
              <div class="min-w-0 flex-1">
                <div class="truncate">{{ inst.name }}</div>
                <div
                  class="font-mono text-[10px]"
                  :class="currentInstance?.name === inst.name ? 'text-white/80' : 'text-faint'"
                >
                  {{ inst.minecraft_version }} · {{ inst.loader }}
                </div>
              </div>
            </button>
          </div>
        </div>

        <button
          v-if="!appStore.runningGame.running"
          type="button"
          class="btn-launch h-[56px] min-w-[224px] px-5 text-left"
          :disabled="launching || appStore.runningGame.launching"
          @click="launchOrStop"
        >
          <Play class="h-5 w-5 shrink-0 fill-current" />
          <div class="min-w-0">
            <div class="text-[15px] font-semibold leading-tight tracking-tight">
              {{ launching || appStore.runningGame.launching ? tr('正在准备启动...', 'Preparing...') : tr('启动游戏', 'Launch Game') }}
            </div>
            <div class="mt-0.5 max-w-[160px] truncate font-mono text-[11px] text-white/85">
              {{
                currentInstance
                  ? `${currentInstance.name} · ${currentInstance.minecraft_version}`
                  : tr('点击安装新实例', 'Click to install')
              }}
            </div>
          </div>
        </button>

        <button
          v-else
          type="button"
          class="btn-stop h-[56px] min-w-[224px] px-5 text-left"
          :disabled="stopping"
          @click="launchOrStop"
        >
          <Square class="h-4 w-4 shrink-0 fill-current" />
          <div class="min-w-0">
            <div class="text-[15px] font-semibold leading-tight">
              {{ stopping ? tr('正在停止...', 'Stopping...') : tr('停止游戏', 'Stop Game') }}
            </div>
            <div class="mt-0.5 max-w-[160px] truncate font-mono text-[11px] text-white/85">
              {{ isCurrentRunning ? currentInstance?.name : appStore.runningGame.instance }}
            </div>
          </div>
        </button>

        <button
          v-if="appStore.instances.length > 0 && !appStore.runningGame.running"
          type="button"
          class="btn-secondary flex h-[56px] w-11 shrink-0 items-center justify-center !rounded-2xl !p-0"
          :title="tr('切换实例', 'Switch instance')"
          @click="showQuickPicker = !showQuickPicker"
        >
          <ChevronUp class="h-4 w-4 transition-transform duration-150" :class="{ 'rotate-180': showQuickPicker }" />
        </button>
      </div>
    </div>

    <NewInstanceModal v-if="showNewModal" @close="showNewModal = false" />
  </div>
</template>
