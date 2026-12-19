<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from 'vue'
import { save } from '@tauri-apps/plugin-dialog'
import {
  Activity,
  Archive,
  CheckCircle2,
  Coffee,
  Download,
  Loader2,
  RefreshCw,
  ScrollText,
  Trash2,
  TriangleAlert,
  XCircle,
} from 'lucide-vue-next'
import { api, extractErrorMessage, type DiscoveredJava, type DoctorReport } from '../lib/api'
import { appStore, pushToast } from '../lib/state'
import { tr } from '../lib/i18n'

const subTab = ref<'java' | 'logs' | 'doctor'>('java')

const javaLoading = ref(false)
const javaInstalling = ref<string | null>(null)
const defaultSelection = ref('auto')
const runtimes = ref<DiscoveredJava[]>([])

const logFilter = ref<'ALL' | 'INFO' | 'WARN' | 'ERROR'>('ALL')
const logQuery = ref('')
const autoScroll = ref(true)
const logBoxRef = ref<HTMLElement | null>(null)
const exportingLogs = ref(false)

const doctorLoading = ref(false)
const doctorReport = ref<DoctorReport | null>(null)

const filteredLogs = computed(() => {
  const q = logQuery.value.trim().toLowerCase()
  return appStore.logs.filter((entry) => {
    if (logFilter.value !== 'ALL' && entry.level !== logFilter.value) return false
    if (q && !entry.line.toLowerCase().includes(q)) return false
    return true
  })
})

async function loadJava() {
  javaLoading.value = true
  try {
    const res = await api.javaList()
    defaultSelection.value = res.default_selection ?? 'auto'
    runtimes.value = Array.isArray(res.runtimes) ? res.runtimes : []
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
    await loadJava()
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    javaInstalling.value = null
  }
}

async function setDefaultJava(spec: string) {
  try {
    await api.javaUse(spec)
    defaultSelection.value = spec
    pushToast('success', tr(`默认 Java 已设为 ${spec}`, `Default Java set to ${spec}`))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function removeJava(component: string) {
  try {
    await api.javaRemove(component)
    pushToast('success', tr(`已移除托管运行时 ${component}`, `Removed managed runtime ${component}`))
    await loadJava()
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  }
}

async function exportLogs() {
  exportingLogs.value = true
  try {
    const picked = await save({
      defaultPath: 'wml-diagnostics.zip',
      filters: [{ name: 'ZIP Archive', extensions: ['zip'] }],
    })
    if (!picked) return
    const out = await api.logExport(picked, appStore.selectedInstance ?? undefined)
    pushToast('success', tr(`脱敏诊断包已导出：${out}`, `Exported diagnostic bundle: ${out}`))
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    exportingLogs.value = false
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
    config_dir: ['配置与数据目录', 'Config & Data Directories'],
    credential_storage: ['凭据安全存储', 'Credential Storage'],
    msa_client_id: ['Microsoft Client ID', 'Microsoft Client ID'],
    java: ['Java 运行环境', 'Java Runtimes'],
    default_instance: ['默认实例健康度', 'Default Instance'],
  }
  const pair = map[id]
  return pair ? tr(pair[0], pair[1]) : id
}

watch(
  () => appStore.logs.length,
  async () => {
    if (!autoScroll.value || subTab.value !== 'logs') return
    await nextTick()
    if (logBoxRef.value) {
      logBoxRef.value.scrollTop = logBoxRef.value.scrollHeight
    }
  },
)

onMounted(() => {
  loadJava()
  runDoctorCheck()
})
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col gap-4">
    <!-- Top Segmented Glass Bar -->
    <div class="card flex shrink-0 flex-wrap items-center justify-between gap-3 px-4 py-3">
      <div class="min-w-0">
        <h1 class="glass-title text-lg">{{ tr('工具与日志', 'Tools & Logs') }}</h1>
        <p class="truncate text-xs text-muted">
          {{ tr('Java 运行时 · 实时控制台日志 · 启动器环境体检', 'Java runtimes · Live console · Diagnostics') }}
        </p>
      </div>

      <div class="card-subtle inline-flex shrink-0 p-1">
        <button
          type="button"
          class="inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition"
          :class="
            subTab === 'java'
              ? 'pigment-pill-active shadow-sm'
              : 'text-muted hover:text-[color:var(--text-primary)]'
          "
          @click="subTab = 'java'"
        >
          <Coffee class="h-3.5 w-3.5" />
          Java
        </button>
        <button
          type="button"
          class="inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition"
          :class="
            subTab === 'logs'
              ? 'pigment-pill-active shadow-sm'
              : 'text-muted hover:text-[color:var(--text-primary)]'
          "
          @click="subTab = 'logs'"
        >
          <ScrollText class="h-3.5 w-3.5" />
          {{ tr('实时日志', 'Live Logs') }}
          <span v-if="appStore.logs.length" class="font-mono text-[10px] opacity-85">
            ({{ appStore.logs.length }})
          </span>
        </button>
        <button
          type="button"
          class="inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition"
          :class="
            subTab === 'doctor'
              ? 'pigment-pill-active shadow-sm'
              : 'text-muted hover:text-[color:var(--text-primary)]'
          "
          @click="subTab = 'doctor'"
        >
          <Activity class="h-3.5 w-3.5" />
          {{ tr('环境体检', 'Doctor') }}
        </button>
      </div>
    </div>

    <!-- Java Manager -->
    <div v-if="subTab === 'java'" class="scroll-stage min-h-0 flex-1 space-y-4 overflow-y-auto pr-1 pb-8">
      <div class="card flex shrink-0 flex-wrap items-center justify-between gap-3 p-4">
        <div class="min-w-0">
          <div class="text-sm font-semibold">{{ tr('一键安装 Mojang 官方 Java 运行时', 'Install Mojang Official Java') }}</div>
          <div class="mt-0.5 text-xs text-muted">
            {{ tr('当前全局策略：', 'Global selection: ') }}
            <span class="font-mono font-semibold text-iris-600">{{ defaultSelection }}</span>
          </div>
        </div>

        <div class="flex flex-wrap items-center gap-2">
          <button
            v-for="ver in ['8', '17', '21']"
            :key="ver"
            class="btn-secondary text-xs"
            :disabled="javaInstalling !== null"
            @click="installJava(ver)"
          >
            <Loader2 v-if="javaInstalling === ver" class="h-3.5 w-3.5 animate-spin text-iris-500" />
            <Download v-else class="h-3.5 w-3.5 text-sage-500" />
            Java {{ ver }}
          </button>
          <button class="btn-secondary text-xs" @click="setDefaultJava('auto')">
            {{ tr('恢复 auto', 'Reset auto') }}
          </button>
          <button class="btn-secondary px-2.5 text-xs" :disabled="javaLoading" @click="loadJava">
            <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': javaLoading }" />
          </button>
        </div>
      </div>

      <div class="card divide-y divide-[color:var(--glass-border-outer)] overflow-hidden">
        <div v-if="javaLoading && runtimes.length === 0" class="flex items-center justify-center gap-2 p-8 text-xs text-muted">
          <Loader2 class="h-4 w-4 animate-spin text-iris-500" />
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
                :class="
                  j.source === 'managed'
                    ? 'bg-sage-500/16 text-sage-600'
                    : 'bg-iris-500/14 text-iris-600'
                "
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
    </div>

    <!-- Live Game Logs -->
    <div v-else-if="subTab === 'logs'" class="card mb-4 flex min-h-0 flex-1 flex-col overflow-hidden sm:mb-5">
      <div class="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-[color:var(--glass-border-outer)] px-4 py-2.5">
        <div class="flex items-center gap-1">
          <button
            v-for="lvl in (['ALL', 'INFO', 'WARN', 'ERROR'] as const)"
            :key="lvl"
            class="rounded-lg px-2.5 py-1 font-mono text-[11px] font-semibold transition"
            :class="
              logFilter === lvl
                ? 'bg-iris-500 text-linen-50'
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
            <input v-model="autoScroll" type="checkbox" class="accent-iris-500" />
            {{ tr('自动滚底', 'Auto-scroll') }}
          </label>
          <button class="btn-secondary py-1.5 text-xs" @click="appStore.logs = []">
            {{ tr('清空', 'Clear') }}
          </button>
          <button class="btn-primary py-1.5 text-xs" :disabled="exportingLogs" @click="exportLogs">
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
          {{ tr('暂无游戏输出日志。启动游戏后日志将实时流式显示在此处。', 'No game logs yet. Output streams here when Minecraft is running.') }}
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

    <!-- Doctor Health Cards -->
    <div v-else class="scroll-stage min-h-0 flex-1 space-y-4 overflow-y-auto pr-1 pb-8">
      <div class="card flex shrink-0 flex-wrap items-center justify-between gap-3 p-4">
        <div class="flex items-center gap-3">
          <div
            class="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl"
            :class="doctorReport?.healthy ? 'bg-sage-500/16 text-sage-600' : 'bg-ochre-500/18 text-ochre-600'"
          >
            <CheckCircle2 v-if="doctorReport?.healthy" class="h-5 w-5" />
            <TriangleAlert v-else class="h-5 w-5" />
          </div>
          <div>
            <div class="text-sm font-semibold">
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

      <div v-if="doctorReport" class="grid grid-cols-[repeat(auto-fill,minmax(260px,1fr))] gap-3.5">
        <div
          v-for="check in doctorReport.checks"
          :key="check.id"
          class="card flex items-start gap-3 p-4"
        >
          <CheckCircle2 v-if="check.status === 'pass'" class="mt-0.5 h-5 w-5 shrink-0 text-sage-500" />
          <TriangleAlert v-else-if="check.status === 'warn'" class="mt-0.5 h-5 w-5 shrink-0 text-ochre-500" />
          <XCircle v-else class="mt-0.5 h-5 w-5 shrink-0 text-clay-500" />
          <div class="min-w-0 flex-1">
            <div class="text-sm font-semibold">{{ doctorLabel(check.id) }}</div>
            <div class="mt-1 break-all font-mono text-xs text-muted">
              {{ check.value }}
            </div>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
