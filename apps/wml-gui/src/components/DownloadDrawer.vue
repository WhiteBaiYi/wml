<script setup lang="ts">
import { computed, ref } from 'vue'
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Clock,
  Download,
  Image,
  Layers,
  ListChecks,
  Loader2,
  Package,
  Sparkles,
  Square,
  Trash2,
  X,
  XCircle,
} from 'lucide-vue-next'
import {
  appStore,
  cancelAllQueueTasks,
  clearFinishedQueueTasks,
  removeOrCancelQueueTask,
  type DownloadQueueItem,
} from '../lib/state'
import { api, formatBytes, formatEta } from '../lib/api'
import { tr } from '../lib/i18n'

const dl = computed(() => appStore.download)
const queue = computed(() => appStore.downloadQueue)
const cancelling = ref(false)

const queuedCount = computed(() => queue.value.filter((i) => i.status === 'queued').length)
const downloadingItem = computed(() => queue.value.find((i) => i.status === 'downloading') ?? null)
const doneCount = computed(() => queue.value.filter((i) => i.status === 'done').length)
const failedQueueCount = computed(() => queue.value.filter((i) => i.status === 'failed').length)
const hasQueue = computed(() => queue.value.length > 0)
const isBusy = computed(() => dl.value.active || queuedCount.value > 0 || Boolean(downloadingItem.value))
const hasErrors = computed(() => dl.value.failures.length > 0 || failedQueueCount.value > 0)

const headerTitle = computed(() => {
  if (downloadingItem.value) {
    const total = queue.value.length
    const pos = Math.min(total, doneCount.value + 1)
    return `${tr('正在下载', 'Downloading')} ${downloadingItem.value.title} (${pos}/${total})`
  }
  if (queuedCount.value > 0) {
    return tr(`下载队列 · ${queuedCount.value} 项等待中`, `Download Queue · ${queuedCount.value} queued`)
  }
  if (hasQueue.value) {
    return tr(`下载队列 (${doneCount.value}/${queue.value.length})`, `Download Queue (${doneCount.value}/${queue.value.length})`)
  }
  return dl.value.stageText || tr('下载任务', 'Downloading')
})

const headerSubline = computed(() => {
  if (dl.value.active) {
    const queueExtra = queuedCount.value > 0 ? tr(` · 排队 ${queuedCount.value} 项`, ` · ${queuedCount.value} queued`) : ''
    return `${dl.value.completedItems}/${Math.max(1, dl.value.totalItems)} · ${formatBytes(dl.value.speedBps)}/s${queueExtra}`
  }
  if (hasQueue.value) {
    return failedQueueCount.value > 0
      ? tr(`已完成 ${doneCount.value} 项 · 失败 ${failedQueueCount.value} 项`, `${doneCount.value} done · ${failedQueueCount.value} failed`)
      : tr(`全部完成（共 ${doneCount.value} 项）`, `All done (${doneCount.value} item(s))`)
  }
  return dl.value.lastSummary
})

const percent = computed(() => {
  const d = dl.value
  if (d.active) {
    if (d.totalBytes && d.totalBytes > 0) {
      return Math.min(100, Math.round((d.downloadedBytes / d.totalBytes) * 100))
    }
    if (d.totalItems > 0) {
      return Math.min(100, Math.round((d.completedItems / d.totalItems) * 100))
    }
    return 0
  }
  if (hasQueue.value) {
    return Math.min(100, Math.round((doneCount.value / Math.max(1, queue.value.length)) * 100))
  }
  return 100
})

function kindIcon(kind: DownloadQueueItem['kind']) {
  switch (kind) {
    case 'mod':
      return Layers
    case 'resourcepack':
      return Image
    case 'shader':
      return Sparkles
    default:
      return Package
  }
}

async function cancelActiveOrAll() {
  cancelling.value = true
  try {
    if (hasQueue.value) {
      await cancelAllQueueTasks()
    } else {
      await api.taskCancel()
    }
  } catch {
    // ignore
  } finally {
    cancelling.value = false
  }
}

function dismiss() {
  clearFinishedQueueTasks()
  if (!isBusy.value) {
    appStore.download.visible = false
    appStore.download.expanded = false
    appStore.download.failures = []
  }
}
</script>

<template>
  <div
    v-if="dl.visible || hasQueue"
    class="pointer-events-auto w-full select-none"
  >
    <div
      class="card relief-surface overflow-hidden"
      :class="hasErrors ? 'ring-2 ring-clay-500/70' : ''"
    >
      <!-- Collapsed / Always-Visible Summary Header (click to expand merged queue & slots) -->
      <button
        type="button"
        class="flex w-full items-center gap-3 px-4 py-3 text-left transition hover:bg-white/10"
        @click="appStore.download.expanded = !appStore.download.expanded"
      >
        <div
          class="mc-slot flex h-9 w-9 shrink-0 items-center justify-center !p-0"
          :class="
            hasErrors
              ? 'text-clay-500'
              : isBusy
                ? 'pigment-text'
                : 'text-sage-600'
          "
        >
          <AlertTriangle v-if="hasErrors" class="h-4 w-4" />
          <Download v-else-if="isBusy" class="h-4 w-4 animate-pulse" />
          <CheckCircle2 v-else class="h-4 w-4" />
        </div>

        <div class="min-w-0 flex-1">
          <div class="flex items-center justify-between gap-2">
            <span class="truncate text-xs font-bold">
              <span v-if="!hasQueue && dl.stageTotal > 0" class="mr-1 font-mono text-ochre-500">
                [{{ dl.stageStep }}/{{ dl.stageTotal }}]
              </span>
              {{ headerTitle }}
            </span>
            <span class="pigment-text shrink-0 font-mono text-[11px] font-bold tabular-nums">
              {{ percent }}%
            </span>
          </div>

          <div class="mc-xp-track mt-1.5">
            <div
              :class="hasErrors ? 'h-full bg-clay-500' : 'mc-xp-fill-iris'"
              :style="{ width: `${percent}%` }"
            />
          </div>

          <div class="mt-1 flex items-center justify-between gap-2 font-mono text-[11px] tabular-nums text-muted">
            <span class="truncate">{{ headerSubline }}</span>
            <span v-if="dl.active" class="shrink-0">ETA {{ formatEta(dl.etaSecs) }}</span>
          </div>
        </div>

        <div class="flex shrink-0 items-center gap-1 text-faint">
          <span
            v-if="hasQueue"
            class="pigment-pill rounded-md px-1.5 py-0.5 font-mono text-[10px] font-semibold"
          >
            {{ queue.length }}
          </span>
          <button
            v-if="isBusy"
            type="button"
            class="inline-flex items-center gap-1 rounded-lg border border-clay-500/40 bg-clay-500/12 px-2 py-1 text-[11px] font-semibold text-clay-600 transition hover:bg-clay-500/20 disabled:opacity-50"
            :disabled="cancelling"
            :title="hasQueue ? tr('取消全部下载任务', 'Cancel all queued downloads') : tr('终止当前下载任务', 'Cancel active download')"
            @click.stop="cancelActiveOrAll"
          >
            <Square class="h-2.5 w-2.5 fill-current" />
            {{ hasQueue ? tr('全停', 'Stop All') : tr('取消', 'Stop') }}
          </button>
          <ChevronUp v-if="!dl.expanded" class="h-4 w-4" />
          <ChevronDown v-else class="h-4 w-4" />
          <span
            v-if="!isBusy"
            class="rounded-lg p-1 hover:bg-white/15"
            @click.stop="dismiss"
          >
            <X class="h-3.5 w-3.5" />
          </span>
        </div>
      </button>

      <!-- Expanded Unified Queue List + Live Worker Slots + Failures -->
      <div
        v-if="dl.expanded"
        class="max-h-80 space-y-3 overflow-y-auto border-t border-[color:var(--glass-border-outer)] px-4 py-3 text-xs"
      >
        <!-- Merged Download Queue List (Addable & Individually Removable / Cancellable!) -->
        <div v-if="hasQueue" class="space-y-2">
          <div class="flex items-center justify-between gap-2">
            <span class="glass-kicker inline-flex items-center gap-1.5">
              <ListChecks class="h-3.5 w-3.5 pigment-text" />
              {{ tr(`下载列表（进行中 ${downloadingItem ? 1 : 0} · 排队 ${queuedCount} · 完成 ${doneCount}）`, `Queue (${downloadingItem ? 1 : 0} active · ${queuedCount} queued · ${doneCount} done)`) }}
            </span>
            <button
              v-if="doneCount > 0 || failedQueueCount > 0"
              type="button"
              class="text-[11px] font-medium text-muted transition hover:text-[color:var(--text-primary)]"
              @click="clearFinishedQueueTasks"
            >
              {{ tr('清理已完成', 'Clear finished') }}
            </button>
          </div>

          <div class="space-y-1.5">
            <div
              v-for="item in queue"
              :key="item.id"
              class="card-subtle flex items-center justify-between gap-2 px-2.5 py-2"
            >
              <div class="flex min-w-0 items-center gap-2">
                <Loader2 v-if="item.status === 'downloading'" class="h-3.5 w-3.5 shrink-0 animate-spin pigment-text" />
                <Clock v-else-if="item.status === 'queued'" class="h-3.5 w-3.5 shrink-0 text-ochre-600" />
                <CheckCircle2 v-else-if="item.status === 'done'" class="h-3.5 w-3.5 shrink-0 text-sage-600" />
                <XCircle v-else class="h-3.5 w-3.5 shrink-0 text-clay-600" />

                <div class="min-w-0">
                  <div class="flex items-center gap-1.5">
                    <component :is="kindIcon(item.kind)" class="h-3 w-3 shrink-0 text-faint" />
                    <span
                      class="truncate text-[11px] font-semibold"
                      :class="{ 'opacity-65': item.status === 'done' || item.status === 'cancelled' }"
                    >
                      {{ item.title }}
                    </span>
                  </div>
                  <div v-if="item.error" class="truncate text-[10px] text-clay-600" :title="item.error">
                    {{ item.error }}
                  </div>
                  <div v-else-if="item.subtitle" class="truncate font-mono text-[10px] text-faint">
                    {{ item.subtitle }}
                  </div>
                </div>
              </div>

              <div class="flex shrink-0 items-center gap-1.5">
                <span
                  class="rounded-md px-1.5 py-0.5 text-[10px] font-semibold"
                  :class="{
                    'pigment-pill': item.status === 'downloading',
                    'pigment-accent-pill': item.status === 'queued',
                    'pigment-secondary-pill': item.status === 'done',
                    'bg-clay-500/15 text-clay-600': item.status === 'failed' || item.status === 'cancelled',
                  }"
                >
                  {{
                    item.status === 'downloading'
                      ? tr('下载中', 'Active')
                      : item.status === 'queued'
                        ? tr('排队中', 'Queued')
                        : item.status === 'done'
                          ? tr('已完成', 'Done')
                          : item.status === 'cancelled'
                            ? tr('已取消', 'Cancelled')
                            : tr('失败', 'Failed')
                  }}
                </span>
                <button
                  type="button"
                  class="rounded-md p-1 text-faint transition hover:bg-clay-500/15 hover:text-clay-600"
                  :title="
                    item.status === 'downloading'
                      ? tr('取消该下载任务', 'Cancel download')
                      : item.status === 'queued'
                        ? tr('从队列移除', 'Remove from queue')
                        : tr('清除此记录', 'Dismiss entry')
                  "
                  @click="removeOrCancelQueueTask(item.id)"
                >
                  <Trash2 v-if="item.status === 'queued'" class="h-3 w-3" />
                  <X v-else class="h-3 w-3" />
                </button>
              </div>
            </div>
          </div>
        </div>

        <!-- Active Transfer Details & Worker Slots -->
        <div v-if="dl.active && dl.slots.length > 0" class="space-y-1.5 border-t border-[color:var(--glass-border-outer)] pt-2.5">
          <div class="flex flex-wrap items-center justify-between gap-2 font-mono text-[11px] tabular-nums text-muted">
            <span>
              {{ formatBytes(dl.downloadedBytes) }}
              <template v-if="dl.totalBytes"> / {{ formatBytes(dl.totalBytes) }}</template>
            </span>
            <div class="flex items-center gap-2">
              <span v-if="dl.retryingItems > 0" class="text-ochre-600">
                {{ tr(`重试 ${dl.retryingItems}`, `retry ${dl.retryingItems}`) }}
              </span>
              <span v-if="dl.failedItems > 0" class="text-clay-600">
                {{ tr(`失败 ${dl.failedItems}`, `fail ${dl.failedItems}`) }}
              </span>
            </div>
          </div>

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
                class="shrink-0 rounded-md bg-ochre-400/20 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-ochre-600"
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

        <!-- Detailed Failure List -->
        <div v-if="dl.failures.length > 0" class="space-y-2 border-t border-[color:var(--glass-border-outer)] pt-2.5">
          <div class="font-bold text-clay-600">
            {{ tr(`下载失败明细 (${dl.failures.length} 项)`, `Failed Downloads (${dl.failures.length})`) }}
          </div>
          <div
            v-for="(fail, i) in dl.failures"
            :key="i"
            class="select-text rounded-xl border border-clay-500/40 bg-clay-500/10 p-2.5 font-mono text-[11px] leading-relaxed"
          >
            <div class="font-bold text-clay-600">[{{ i + 1 }}] {{ fail.label }}</div>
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
