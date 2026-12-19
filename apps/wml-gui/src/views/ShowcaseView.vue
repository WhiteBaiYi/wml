<script setup lang="ts">
import { computed, ref } from 'vue'
import { ChevronUp, Play, ShieldCheck, Square } from 'lucide-vue-next'
import SkinAvatar2D from '../components/SkinAvatar2D.vue'
import McBlockIcon from '../components/McBlockIcon.vue'
import NewInstanceModal from '../components/NewInstanceModal.vue'
import { api, extractErrorMessage, type Instance } from '../lib/api'
import { appStore, pushToast, refreshBootstrap } from '../lib/state'
import { tr } from '../lib/i18n'

const showNewModal = ref(false)
const showQuickPicker = ref(false)
const launching = ref(false)
const stopping = ref(false)

const currentInstance = computed<Instance | null>(() => {
  if (appStore.instances.length === 0) return null
  if (appStore.selectedInstance) {
    const found = appStore.instances.find((i) => i.name === appStore.selectedInstance)
    if (found) return found
  }
  return appStore.instances[0]
})

const currentAccount = computed(
  () => appStore.accounts.find((a) => a.username === appStore.selectedAccount) ?? appStore.accounts[0] ?? null,
)

const isCurrentRunning = computed(
  () => appStore.runningGame.running && appStore.runningGame.instance === currentInstance.value?.name,
)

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
    pushToast('warn', tr('请先完成 Microsoft 正版登录', 'Please sign in with Microsoft first'))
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
</script>

<template>
  <!-- Pure Unobstructed Showcase View: artwork/video front-and-center, zero duplicate controls -->
  <div class="flex min-h-0 flex-1 flex-col justify-between pb-4 sm:pb-5">
    <!-- Top-Left Minimal Player & Active Instance Capsule -->
    <div class="flex items-start">
      <div class="card relief-surface flex items-center gap-3 px-3.5 py-2.5">
        <button
          type="button"
          class="mc-slot shrink-0 transition hover:scale-105"
          :title="tr('管理账号与 2D 皮肤', 'Manage account & 2D skin')"
          @click="appStore.activeTab = 'settings'"
        >
          <SkinAvatar2D :src="appStore.skinProfile?.active_skin_data_url" :size="44" rounded="rounded-md" />
        </button>

        <div class="min-w-0">
          <div class="flex items-center gap-1.5">
            <span class="glass-title truncate text-sm">
              {{ currentAccount ? currentAccount.username : tr('未登录正版账号', 'Sign In') }}
            </span>
            <ShieldCheck v-if="currentAccount?.ownership_verified" class="h-3.5 w-3.5 shrink-0 pigment-secondary-text" />
          </div>
          <div v-if="currentInstance" class="mt-0.5 flex flex-wrap items-center gap-1.5">
            <span class="pigment-pill rounded-md px-1.5 py-0.5 font-mono text-[10px] font-semibold">
              {{ currentInstance.name }}
            </span>
            <span class="glass-text font-mono text-[11px] font-medium">
              MC {{ currentInstance.minecraft_version }} · <span class="capitalize">{{ currentInstance.loader }}</span>
            </span>
          </div>
          <div v-else class="glass-text mt-0.5 text-xs text-muted">
            {{ tr('尚未安装实例', 'No instance yet') }}
          </div>
        </div>
      </div>
    </div>

    <!-- Open Breathing Canvas -->
    <div class="flex-1" />

    <!-- Bottom-Right Iconic Tactile Launch Plaque -->
    <div class="flex items-end justify-end">
      <div class="relative flex items-center gap-2">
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
                  :class="currentInstance?.name === inst.name ? 'opacity-80' : 'text-faint'"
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
            <div class="mt-0.5 max-w-[160px] truncate font-mono text-[11px] opacity-85">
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
            <div class="mt-0.5 max-w-[160px] truncate font-mono text-[11px] opacity-85">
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
