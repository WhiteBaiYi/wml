<script setup lang="ts">
import { computed, ref } from 'vue'
import {
  AlertTriangle,
  Coffee,
  Download,
  Loader2,
  LogIn,
  Package,
  Play,
  Settings,
  X,
  XCircle,
} from 'lucide-vue-next'
import { api, extractErrorMessage, type LaunchPreflightIssue, type LaunchPreflightReport } from '../lib/api'
import { appStore, openSettingsSection, pushToast, refreshBootstrap } from '../lib/state'
import { tr } from '../lib/i18n'

const props = defineProps<{ report: LaunchPreflightReport }>()
const emit = defineEmits<{ (e: 'close'): void }>()

const busyAction = ref<string | null>(null)

const javaIssue = computed(() =>
  props.report.issues.find((i) => i.code === 'java_missing' || i.code === 'java_too_old'),
)
const hasNoAccount = computed(() => props.report.issues.some((i) => i.code === 'no_account'))
const hasPendingMods = computed(() =>
  props.report.issues.some((i) => i.code === 'pending_curseforge_mods'),
)
const hasInvalidNative = computed(() =>
  props.report.issues.some((i) => i.code === 'invalid_native_lib'),
)
const hasNotReady = computed(() => props.report.issues.some((i) => i.code === 'instance_not_ready'))

const canProceedDirectly = computed(
  () => !hasNoAccount.value && !hasNotReady.value && !hasInvalidNative.value && !javaIssue.value,
)
const canForceWithOldJava = computed(
  () =>
    !hasNoAccount.value &&
    !hasNotReady.value &&
    !hasInvalidNative.value &&
    javaIssue.value?.code === 'java_too_old',
)

function issueTitle(issue: LaunchPreflightIssue): string {
  switch (issue.code) {
    case 'no_account':
      return tr('尚未登录官方 Microsoft 正版账号', 'Not signed in with Microsoft')
    case 'java_missing':
      return tr(
        `未检测到所需的 Java ${issue.required_java_major ?? props.report.required_java_major}`,
        `Required Java ${issue.required_java_major ?? props.report.required_java_major} not found`,
      )
    case 'java_too_old':
      return tr(
        `Java 版本过低（需要 Java ${issue.required_java_major}，当前仅检测到 Java ${issue.found_java_major}）`,
        `Java version too old (needs Java ${issue.required_java_major}, found Java ${issue.found_java_major})`,
      )
    case 'pending_curseforge_mods':
      return tr(
        `仍有 ${issue.pending_mods_count ?? 0} 个受限 CurseForge 模组未补全`,
        `${issue.pending_mods_count ?? 0} restricted CurseForge mod(s) pending`,
      )
    case 'low_memory':
      return tr(
        `内存分配偏低或范围异常（${issue.detail ?? ''}）`,
        `Low or invalid memory config (${issue.detail ?? ''})`,
      )
    case 'invalid_native_lib':
      return tr(
        `自定义 ${issue.detail ?? '原生库'} 路径不存在`,
        `Custom ${issue.detail ?? 'native library'} path does not exist`,
      )
    case 'instance_not_ready':
      return tr(
        `实例尚未安装完成（状态：${issue.detail ?? 'unknown'}）`,
        `Instance is not ready (state: ${issue.detail ?? 'unknown'})`,
      )
    default:
      return issue.code
  }
}

function issueDesc(issue: LaunchPreflightIssue): string {
  switch (issue.code) {
    case 'no_account':
      return tr(
        'WML 仅支持官方正版登录，请先前往「账号与设置」完成 Microsoft 授权。',
        'Please sign in with an official Microsoft account in Account & Settings before launching.',
      )
    case 'java_missing':
      return tr(
        `Minecraft ${props.report.minecraft_version} 需要 Java ${issue.required_java_major}。你可以下方一键自动下载 Mojang 官方 Java ${issue.required_java_major} 并立即启动游戏。`,
        `Minecraft ${props.report.minecraft_version} requires Java ${issue.required_java_major}. You can auto-download the official Mojang Java ${issue.required_java_major} runtime and launch.`,
      )
    case 'java_too_old':
      return tr(
        `Minecraft ${props.report.minecraft_version} 使用了仅支持 Java ${issue.required_java_major}+ 的字节码与 JVM 参数，用旧版 Java ${issue.found_java_major} 会直接闪退。建议一键下载 Mojang 官方 Java ${issue.required_java_major}。`,
        `Minecraft ${props.report.minecraft_version} requires Java ${issue.required_java_major}+ and will crash on Java ${issue.found_java_major}. Auto-downloading official Java ${issue.required_java_major} is strongly recommended.`,
      )
    case 'pending_curseforge_mods':
      return tr(
        '整合包内有部分作者限制自动下载的模组，建议先在实例「Mod 模组」页一键补全；你也可以先忽略直接启动。',
        'Some CurseForge mods require manual browser download. You can finish them in Instance -> Mods, or launch anyway.',
      )
    case 'low_memory':
      return tr(
        '模组实例建议至少分配 2048 MiB 以上最大内存，否则加载阶段可能内存溢出。',
        'Modded instances generally need at least 2048 MiB max memory to avoid out-of-memory crashes.',
      )
    case 'invalid_native_lib':
      return tr(
        '请前往实例设置重新选择自定义原生库路径，或改回 bundled / system。',
        'Update the custom native library path in instance settings or switch back to bundled/system.',
      )
    case 'instance_not_ready':
      return tr(
        '上次安装可能意外中断，请删除后重新安装或再次导入该实例。',
        'Previous installation may have been interrupted. Please reinstall this instance.',
      )
    default:
      return issue.detail ?? ''
  }
}

async function installRequiredJavaAndLaunch() {
  const major = javaIssue.value?.required_java_major ?? props.report.required_java_major
  const spec = javaIssue.value?.suggested_java_component || String(major)
  busyAction.value = 'install_java'
  try {
    pushToast('info', tr(`开始下载 Mojang 官方 Java ${major}...`, `Downloading official Mojang Java ${major}...`))
    const installed = await api.javaAdd(spec)
    // Ensure stale pinned older Java selection won't override the newly installed runtime
    if (appStore.config?.java?.selection && appStore.config.java.selection !== 'auto') {
      await api.javaUse('auto').catch(() => {})
    }
    await api.instSet(props.report.instance_name, { java_selection: 'inherit' }).catch(() => {})
    pushToast(
      'success',
      tr(`已安装官方 Java ${installed.version_name}，正在启动游戏...`, `Installed Java ${installed.version_name}, launching...`),
    )
    await refreshBootstrap()
    emit('close')
    const recheck = await api.instPreflight(props.report.instance_name)
    if (recheck.ok) {
      await api.instLaunch(props.report.instance_name, false)
    } else {
      appStore.preflightReport = recheck
    }
  } catch (err) {
    const msg = extractErrorMessage(err)
    if (!msg.toLowerCase().includes('cancelled')) {
      pushToast('error', msg)
    }
  } finally {
    busyAction.value = null
  }
}

async function cancelOrClose() {
  if (busyAction.value === 'install_java') {
    await api.taskCancel().catch(() => {})
    busyAction.value = null
  }
  emit('close')
}

async function launchAnyway(allowIncompatibleJava: boolean) {
  busyAction.value = 'launch'
  try {
    emit('close')
    await api.instLaunch(props.report.instance_name, allowIncompatibleJava)
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    busyAction.value = null
  }
}

function goToAccountLogin() {
  emit('close')
  openSettingsSection('account')
}

function goToJavaManager() {
  emit('close')
  openSettingsSection('java')
}

function goToInstanceManage() {
  emit('close')
  appStore.selectedInstanceDetail = props.report.instance_name
  appStore.instanceDetailTab = hasPendingMods.value ? 'manage' : 'overview'
  appStore.activeTab = 'instances'
}
</script>

<template>
  <Teleport to="body">
    <div class="fixed inset-0 z-50 flex items-center justify-center bg-black/35 p-4 backdrop-blur-sm">
      <div class="card w-full max-w-lg overflow-hidden shadow-2xl">
        <div class="flex items-center justify-between border-b border-[color:var(--glass-border-outer)] px-5 py-3.5">
          <div class="flex items-center gap-2">
            <AlertTriangle class="h-4 w-4 text-ochre-600" />
            <h3 class="text-sm font-semibold">
              {{ tr('启动前环境检查提示', 'Pre-Launch Check') }}
            </h3>
            <span class="pigment-pill rounded-md px-2 py-0.5 font-mono text-[10px] font-semibold">
              {{ report.instance_name }} · MC {{ report.minecraft_version }}
            </span>
          </div>
          <button
            class="rounded-lg p-1 text-faint hover:bg-black/8 hover:text-[color:var(--text-primary)]"
            @click="cancelOrClose"
          >
            <X class="h-4 w-4" />
          </button>
        </div>

        <div class="space-y-3 p-5">
          <div
            v-for="(issue, idx) in report.issues"
            :key="`${issue.code}-${idx}`"
            class="card-subtle flex items-start gap-3 p-3.5"
          >
            <XCircle v-if="issue.severity === 'blocking'" class="mt-0.5 h-4 w-4 shrink-0 text-clay-600" />
            <AlertTriangle v-else class="mt-0.5 h-4 w-4 shrink-0 text-ochre-600" />
            <div class="min-w-0 flex-1">
              <div class="text-xs font-semibold">{{ issueTitle(issue) }}</div>
              <p class="mt-1 text-[11px] leading-relaxed text-muted">{{ issueDesc(issue) }}</p>
            </div>
          </div>

          <div class="flex flex-wrap items-center justify-end gap-2 pt-2">
            <button
              type="button"
              class="btn-secondary text-xs"
              @click="cancelOrClose"
            >
              {{ busyAction === 'install_java' ? tr('终止下载', 'Cancel Download') : tr('取消', 'Cancel') }}
            </button>

            <button
              v-if="hasNoAccount"
              type="button"
              class="btn-primary text-xs"
              :disabled="busyAction !== null"
              @click="goToAccountLogin"
            >
              <LogIn class="h-3.5 w-3.5" />
              {{ tr('前往账号登录', 'Sign In') }}
            </button>

            <template v-else-if="javaIssue">
              <button
                type="button"
                class="btn-secondary text-xs"
                :disabled="busyAction !== null"
                @click="goToJavaManager"
              >
                <Coffee class="h-3.5 w-3.5" />
                {{ tr('前往 Java 管理', 'Java Manager') }}
              </button>

              <button
                v-if="canForceWithOldJava"
                type="button"
                class="btn-secondary text-xs"
                :disabled="busyAction !== null"
                @click="launchAnyway(true)"
              >
                {{ tr('仍尝试强行启动', 'Force Launch') }}
              </button>

              <button
                type="button"
                class="btn-primary text-xs"
                :disabled="busyAction !== null"
                @click="installRequiredJavaAndLaunch"
              >
                <Loader2 v-if="busyAction === 'install_java'" class="h-3.5 w-3.5 animate-spin" />
                <Download v-else class="h-3.5 w-3.5" />
                {{
                  busyAction === 'install_java'
                    ? tr(`正在安装 Java ${javaIssue.required_java_major}...`, `Installing Java ${javaIssue.required_java_major}...`)
                    : tr(`一键下载官方 Java ${javaIssue.required_java_major} 并启动`, `Download Java ${javaIssue.required_java_major} & Launch`)
                }}
              </button>
            </template>

            <template v-else>
              <button
                v-if="hasPendingMods || hasInvalidNative || !canProceedDirectly"
                type="button"
                class="btn-secondary text-xs"
                :disabled="busyAction !== null"
                @click="goToInstanceManage"
              >
                <Package v-if="hasPendingMods" class="h-3.5 w-3.5" />
                <Settings v-else class="h-3.5 w-3.5" />
                {{ hasPendingMods ? tr('前往模组补全', 'Fix Pending Mods') : tr('前往实例设置', 'Instance Settings') }}
              </button>

              <button
                v-if="canProceedDirectly"
                type="button"
                class="btn-primary text-xs"
                :disabled="busyAction !== null"
                @click="launchAnyway(false)"
              >
                <Play class="h-3.5 w-3.5 fill-current" />
                {{ tr('忽略警告并继续启动', 'Continue & Launch') }}
              </button>
            </template>
          </div>
        </div>
      </div>
    </div>
  </Teleport>
</template>
