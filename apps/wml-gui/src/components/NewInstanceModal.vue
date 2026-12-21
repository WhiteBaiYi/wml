<script setup lang="ts">
import { onMounted, ref, watch } from 'vue'
import { open } from '@tauri-apps/plugin-dialog'
import { FolderOpen, Loader2, Package, Sparkles, X } from 'lucide-vue-next'
import { api, extractErrorMessage, type VersionCatalogItem } from '../lib/api'
import { pushToast, refreshBootstrap } from '../lib/state'
import { tr } from '../lib/i18n'

const emit = defineEmits<{
  close: []
  installed: [name: string]
}>()

const mode = ref<'version' | 'modpack'>('version')
const mcVersions = ref<VersionCatalogItem[]>([])
const loaderVersions = ref<VersionCatalogItem[]>([])
const loadingVersions = ref(false)
const loadingLoaderVersions = ref(false)
const installing = ref(false)

const includeSnapshots = ref(false)
const selectedMc = ref('')
const selectedLoader = ref<'vanilla' | 'fabric' | 'quilt' | 'forge' | 'neoforge'>('fabric')
const selectedLoaderVersion = ref('')
const instanceName = ref('')
const setDefault = ref(true)
const modpackPath = ref('')

async function loadMcVersions() {
  loadingVersions.value = true
  try {
    mcVersions.value = await api.instSearchVersions({ snapshots: includeSnapshots.value })
    if (!selectedMc.value && mcVersions.value.length > 0) {
      selectedMc.value = mcVersions.value[0].id
    }
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    loadingVersions.value = false
  }
}

async function loadLoaderVersions() {
  if (selectedLoader.value === 'vanilla' || !selectedMc.value) {
    loaderVersions.value = []
    selectedLoaderVersion.value = ''
    return
  }
  loadingLoaderVersions.value = true
  try {
    loaderVersions.value = await api.instSearchVersions({
      loader: selectedLoader.value,
      mc: selectedMc.value,
    })
    selectedLoaderVersion.value = loaderVersions.value[0]?.id ?? ''
  } catch {
    loaderVersions.value = []
    selectedLoaderVersion.value = ''
  } finally {
    loadingLoaderVersions.value = false
  }
}

async function pickModpack() {
  const picked = await open({
    multiple: false,
    filters: [
      {
        name: 'Minecraft Modpack',
        extensions: ['mrpack', 'zip', 'tar.gz', 'tgz', '7z'],
      },
    ],
  })
  if (typeof picked === 'string') {
    modpackPath.value = picked
  }
}

async function submit() {
  const source = mode.value === 'modpack' ? modpackPath.value.trim() : selectedMc.value.trim()
  if (!source) return
  installing.value = true
  try {
    const res = await api.instAdd({
      source,
      name: instanceName.value.trim() || null,
      loader: mode.value === 'version' ? selectedLoader.value : null,
      loader_version:
        mode.value === 'version' && selectedLoader.value !== 'vanilla' && selectedLoaderVersion.value
          ? selectedLoaderVersion.value
          : null,
      select_after: setDefault.value,
    })
    await refreshBootstrap()
    pushToast(
      'success',
      tr(`实例 '${res.instance.name}' 安装完成！`, `Installed instance '${res.instance.name}'!`),
    )
    if (res.pending_mods.length > 0) {
      pushToast(
        'warn',
        tr(
          `有 ${res.pending_mods.length} 个 CurseForge 受限 Mod 待补充，可在实例 Mod 页一键补全。`,
          `${res.pending_mods.length} restricted CurseForge mod(s) pending; complete them in the Mods tab.`,
        ),
      )
    }
    emit('installed', res.instance.name)
    emit('close')
  } catch (err) {
    const msg = extractErrorMessage(err)
    if (!msg.toLowerCase().includes('cancelled')) {
      pushToast('error', msg)
    }
  } finally {
    installing.value = false
  }
}

async function cancelOrClose() {
  if (installing.value) {
    await api.taskCancel().catch(() => {})
    installing.value = false
  }
  emit('close')
}

onMounted(loadMcVersions)
watch(includeSnapshots, loadMcVersions)
watch([selectedMc, selectedLoader], loadLoaderVersions)
</script>

<template>
  <Teleport to="body">
    <div class="fixed inset-0 z-40 flex items-center justify-center bg-black/35 p-4 backdrop-blur-sm">
    <div class="card w-full max-w-lg overflow-hidden shadow-2xl">
      <div class="flex items-center justify-between border-b border-[color:var(--glass-border-outer)] px-5 py-3.5">
        <h3 class="text-base font-semibold tracking-tight">{{ tr('新建游戏实例', 'New Game Instance') }}</h3>
        <button class="rounded-lg p-1 text-faint hover:bg-iris-500/10 hover:text-[color:var(--text-primary)]" @click="emit('close')">
          <X class="h-4 w-4" />
        </button>
      </div>

      <div class="p-5">
        <div class="card-subtle mb-4 grid grid-cols-2 gap-1.5 p-1">
          <button
            class="flex items-center justify-center gap-1.5 rounded-lg py-2 text-xs font-semibold transition"
            :class="
              mode === 'version'
                ? 'pigment-pill-active shadow-sm'
                : 'text-[color:var(--text-primary)] hover:bg-white/60'
            "
            @click="mode = 'version'"
          >
            <Sparkles class="h-3.5 w-3.5" />
            {{ tr('安装官方版本', 'Install Version') }}
          </button>
          <button
            class="flex items-center justify-center gap-1.5 rounded-lg py-2 text-xs font-semibold transition"
            :class="
              mode === 'modpack'
                ? 'pigment-pill-active shadow-sm'
                : 'text-[color:var(--text-primary)] hover:bg-white/60'
            "
            @click="mode = 'modpack'"
          >
            <Package class="h-3.5 w-3.5" />
            {{ tr('导入本地整合包', 'Import Modpack') }}
          </button>
        </div>

        <div v-if="mode === 'version'" class="space-y-3.5">
          <div>
            <div class="mb-1.5 flex items-center justify-between">
              <label class="text-xs font-medium text-muted">
                {{ tr('Minecraft 版本', 'Minecraft Version') }}
              </label>
              <label class="flex cursor-pointer items-center gap-1.5 text-xs text-muted">
                <input v-model="includeSnapshots" type="checkbox" class="accent-iris-500" />
                {{ tr('包含快照版', 'Snapshots') }}
              </label>
            </div>
            <select v-model="selectedMc" class="input-base font-mono text-xs" :disabled="loadingVersions">
              <option v-if="loadingVersions" value="">{{ tr('加载官方清单中...', 'Loading manifest...') }}</option>
              <option v-for="v in mcVersions" :key="v.id" :value="v.id">
                {{ v.id }} ({{ v.kind }}{{ v.release_time ? `, ${v.release_time}` : '' }})
              </option>
            </select>
          </div>

          <div>
            <label class="mb-1.5 block text-xs font-medium text-muted">
              {{ tr('模组加载器', 'Mod Loader') }}
            </label>
            <div class="grid grid-cols-5 gap-1.5">
              <button
                v-for="ld in (['vanilla', 'fabric', 'neoforge', 'forge', 'quilt'] as const)"
                :key="ld"
                type="button"
                class="rounded-xl border px-2 py-2 text-xs font-semibold capitalize transition"
                :class="
                  selectedLoader === ld
                    ? 'pigment-pill-active border-[color:var(--pigment-primary-deep)] shadow-sm'
                    : 'border-[color:var(--glass-border-outer)] bg-white/75 text-[color:var(--text-primary)] hover:bg-white'
                "
                @click="selectedLoader = ld"
              >
                {{ ld }}
              </button>
            </div>
          </div>

          <div v-if="selectedLoader !== 'vanilla'">
            <label class="mb-1.5 block text-xs font-medium text-muted">
              {{ tr('加载器版本', 'Loader Version') }}
            </label>
            <select v-model="selectedLoaderVersion" class="input-base font-mono text-xs" :disabled="loadingLoaderVersions">
              <option value="">{{ tr('自动选择最新稳定版', 'Latest stable (auto)') }}</option>
              <option v-for="lv in loaderVersions" :key="lv.id" :value="lv.id">
                {{ lv.id }} ({{ lv.kind }})
              </option>
            </select>
          </div>
        </div>

        <div v-else class="space-y-3.5">
          <div>
            <label class="mb-1.5 block text-xs font-medium text-muted">
              {{ tr('整合包文件 (.mrpack / .zip / .tar.gz / .7z)', 'Modpack Archive (.mrpack / .zip / .tar.gz / .7z)') }}
            </label>
            <div class="flex gap-2">
              <input
                v-model="modpackPath"
                class="input-base font-mono text-xs"
                :placeholder="tr('选择或粘贴整合包路径...', 'Choose or paste archive path...')"
              />
              <button type="button" class="btn-secondary shrink-0" @click="pickModpack">
                <FolderOpen class="h-4 w-4 text-ochre-500 dark:text-ochre-300" />
                {{ tr('浏览', 'Browse') }}
              </button>
            </div>
          </div>
        </div>

        <div class="mt-4 space-y-3">
          <div>
            <label class="mb-1.5 block text-xs font-medium text-muted">
              {{ tr('实例名称（留空自动命名）', 'Instance Name (optional)') }}
            </label>
            <input
              v-model="instanceName"
              class="input-base"
              :placeholder="selectedMc ? `${selectedLoader}-${selectedMc}` : 'my-instance'"
            />
          </div>

          <label class="flex cursor-pointer items-center gap-2 text-xs text-muted">
            <input v-model="setDefault" type="checkbox" class="accent-iris-500" />
            {{ tr('安装完成后设为默认启动实例', 'Set as default instance after install') }}
          </label>
        </div>

        <div class="mt-5 flex justify-end gap-2">
          <button type="button" class="btn-secondary" @click="cancelOrClose">
            {{ installing ? tr('终止安装', 'Cancel Install') : tr('取消', 'Cancel') }}
          </button>
          <button
            type="button"
            class="btn-primary"
            :disabled="installing || (mode === 'version' ? !selectedMc : !modpackPath.trim())"
            @click="submit"
          >
            <Loader2 v-if="installing" class="h-4 w-4 animate-spin" />
            {{ installing ? tr('正在安装...', 'Installing...') : tr('开始安装', 'Install') }}
          </button>
        </div>
      </div>
      </div>
    </div>
  </Teleport>
</template>
