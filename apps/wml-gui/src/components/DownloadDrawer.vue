<script setup lang="ts">
import { computed } from 'vue'
import { AlertTriangle, CheckCircle2, ChevronDown, ChevronUp, Download, X } from 'lucide-vue-next'
import { appStore } from '../lib/state'
import { formatBytes, formatEta } from '../lib/api'
import { tr } from '../lib/i18n'

const dl = computed(() => appStore.download)

const percent = computed(() => {
  const d = dl.value
  if (d.totalBytes && d.totalBytes > 0) {
    return Math.min(100, Math.round((d.downloadedBytes / d.totalBytes) * 100))
  }
  if (d.totalItems > 0) {
    return Math.min(100, Math.round((d.completedItems / d.totalItems) * 100))
  }
  return d.active ? 0 : 100
})

function dismiss() {
  appStore.download.visible = false
  appStore.download.expanded = false
  appStore.download.failures = []
}
</script>

<template>
  <div
    v-if="dl.visible"
    class="fixed bottom-4 left-4 z-40 w-[370px] max-w-[calc(100vw-2rem)] select-none"
  >
    <div
      class="card overflow-hidden"
      :class="dl.failures.length > 0 ? 'ring-2 ring-clay-500/70' : ''"
    >

      <button
        type="button"
        class="flex w-full items-center gap-3 px-4 py-3 text-left transition hover:bg-white/10"
        @click="appStore.download.expanded = !appStore.download.expanded"
      >
        <div
          class="mc-slot flex h-9 w-9 shrink-0 items-center justify-center !p-0"
          :class="
            dl.failures.length > 0
              ? 'text-clay-300'
              : dl.active
                ? 'text-iris-300'
                : 'text-sage-300'
          "
        >
          <AlertTriangle v-if="dl.failures.length > 0" class="h-4 w-4" />
          <Download v-else-if="dl.active" class="h-4 w-4 animate-pulse" />
          <CheckCircle2 v-else class="h-4 w-4" />
        </div>

        <div class="min-w-0 flex-1">
          <div class="flex items-center justify-between gap-2">
            <span class="truncate text-xs font-bold">
              <span v-if="dl.stageTotal > 0" class="mr-1 font-mono text-ochre-500 dark:text-ochre-300">
                [{{ dl.stageStep }}/{{ dl.stageTotal }}]
              </span>
              {{ dl.stageText || tr('下载任务', 'Downloading') }}
            </span>
            <span class="font-mono text-[11px] font-bold tabular-nums text-iris-600 dark:text-iris-200">
              {{ percent }}%
            </span>
          </div>

          <!-- Minecraft Segmented XP Progress Bar -->
          <div class="mc-xp-track mt-1.5">
            <div
              :class="dl.failures.length > 0 ? 'h-full bg-clay-500' : 'mc-xp-fill-iris'"
              :style="{ width: `${percent}%` }"
            />
          </div>

          <div class="mt-1 flex items-center justify-between font-mono text-[11px] tabular-nums text-muted">
            <span v-if="dl.active">
              {{ dl.completedItems }}/{{ dl.totalItems }} · {{ formatBytes(dl.speedBps) }}/s
            </span>
            <span v-else class="truncate">{{ dl.lastSummary }}</span>
            <span v-if="dl.active">ETA {{ formatEta(dl.etaSecs) }}</span>
          </div>
        </div>

        <div class="flex items-center gap-1 text-faint">
          <ChevronUp v-if="!dl.expanded" class="h-4 w-4" />
          <ChevronDown v-else class="h-4 w-4" />
          <span
            v-if="!dl.active"
            class="rounded-lg p-1 hover:bg-white/15"
            @click.stop="dismiss"
          >
            <X class="h-3.5 w-3.5" />
          </span>
        </div>
      </button>

      <!-- Expanded Worker Slots & Failure Details -->
      <div
        v-if="dl.expanded"
        class="max-h-72 overflow-y-auto border-t border-[color:var(--glass-border-outer)] px-4 py-3 text-xs"
      >
        <div
          v-if="dl.active"
          class="mb-2 flex flex-wrap items-center justify-between gap-2 font-mono text-[11px] tabular-nums text-muted"
        >
          <span>
            {{ formatBytes(dl.downloadedBytes) }}
            <template v-if="dl.totalBytes"> / {{ formatBytes(dl.totalBytes) }}</template>
          </span>
          <div class="flex items-center gap-2">
            <span v-if="dl.retryingItems > 0" class="text-ochre-500 dark:text-ochre-300">
              {{ tr(`重试 ${dl.retryingItems}`, `retry ${dl.retryingItems}`) }}
            </span>
            <span v-if="dl.failedItems > 0" class="text-clay-500 dark:text-clay-300">
              {{ tr(`失败 ${dl.failedItems}`, `fail ${dl.failedItems}`) }}
            </span>
          </div>
        </div>

        <div v-if="dl.slots.length > 0" class="space-y-1.5">
          <div
            v-for="s in dl.slots"
            :key="s.slot"
            class="card-subtle px-2.5 py-2"
          >
            <div class="flex items-center justify-between gap-2">
              <span
                class="truncate font-mono text-[11px]"
                :class="s.active ? 'font-medium' : 'text-faint'"
              >
                {{ s.active ? s.label : tr('(等待任务)', '(idle)') }}
              </span>
              <span
                v-if="s.active && s.attempt > 1"
                class="shrink-0 rounded-md bg-ochre-400/20 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-ochre-600 dark:text-ochre-300"
              >
                {{ tr(`重试 ${s.attempt}/${s.maxAttempts}`, `retry ${s.attempt}/${s.maxAttempts}`) }}
              </span>
            </div>
            <div v-if="s.active" class="mt-1.5 flex items-center gap-2">
              <div class="mc-xp-track !h-2 flex-1">
                <div
                  class="mc-xp-fill"
                  :style="{
                    width:
                      s.totalBytes && s.totalBytes > 0
                        ? `${Math.min(100, Math.round((s.downloadedBytes / s.totalBytes) * 100))}%`
                        : '35%',
                  }"
                />
              </div>
              <span class="shrink-0 font-mono text-[10px] tabular-nums text-muted">
                {{ formatBytes(s.downloadedBytes) }}
                <template v-if="s.totalBytes">/{{ formatBytes(s.totalBytes) }}</template>
                · {{ formatBytes(s.speedBps) }}/s
              </span>
            </div>
          </div>
        </div>

        <div v-if="dl.failures.length > 0" class="mt-2.5 space-y-2">
          <div class="font-bold text-clay-600 dark:text-clay-300">
            {{ tr(`下载失败明细 (${dl.failures.length} 项)`, `Failed Downloads (${dl.failures.length})`) }}
          </div>
          <div
            v-for="(fail, i) in dl.failures"
            :key="i"
            class="select-text rounded-xl border border-clay-500/40 bg-clay-500/10 p-2.5 font-mono text-[11px] leading-relaxed"
          >
            <div class="font-bold text-clay-600 dark:text-clay-300">[{{ i + 1 }}] {{ fail.label }}</div>
            <div class="break-all text-muted">URL: {{ fail.url }}</div>
            <div class="text-muted">
              {{ tr(`尝试 ${fail.attempts} 次`, `Attempts: ${fail.attempts}`) }} · {{ fail.error.detail }}
            </div>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
