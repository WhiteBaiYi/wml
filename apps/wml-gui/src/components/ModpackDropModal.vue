<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { Loader2, Package, X } from 'lucide-vue-next'
import { api, extractErrorMessage, type ModpackInspection } from '../lib/api'
import { pushToast, refreshBootstrap } from '../lib/state'
import { tr } from '../lib/i18n'

const props = defineProps<{
  archivePath: string
}>()

const emit = defineEmits<{
  close: []
}>()

const inspecting = ref(true)
const installing = ref(false)
const inspection = ref<ModpackInspection | null>(null)
const customName = ref('')

onMounted(async () => {
  try {
    inspection.value = await api.instInspectModpack(props.archivePath)
    customName.value = inspection.value.name
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    inspecting.value = false
  }
})

async function confirmInstall() {
  installing.value = true
  try {
    const res = await api.instAdd({
      source: props.archivePath,
      name: customName.value.trim() || null,
      select_after: true,
    })
    await refreshBootstrap()
    pushToast(
      'success',
      tr(`整合包实例 '${res.instance.name}' 已安装！`, `Installed modpack '${res.instance.name}'!`),
    )
    emit('close')
  } catch (err) {
    pushToast('error', extractErrorMessage(err))
  } finally {
    installing.value = false
  }
}
</script>

<template>
  <div class="fixed inset-0 z-50 flex items-center justify-center bg-black/35 p-4 backdrop-blur-sm">
    <div class="card w-full max-w-md overflow-hidden shadow-2xl">
      <div class="flex items-center justify-between border-b border-[color:var(--glass-border-outer)] px-5 py-3.5">
        <div class="flex items-center gap-2">
          <Package class="h-4 w-4 text-iris-500 dark:text-iris-300" />
          <h3 class="text-sm font-semibold">{{ tr('导入拖入的整合包', 'Import Dropped Modpack') }}</h3>
        </div>
        <button class="rounded-lg p-1 text-faint hover:bg-iris-500/10" @click="emit('close')">
          <X class="h-4 w-4" />
        </button>
      </div>

      <div class="p-5">
        <div v-if="inspecting" class="flex items-center gap-2 py-6 text-sm text-muted">
          <Loader2 class="h-4 w-4 animate-spin text-iris-400" />
          {{ tr('正在解析整合包清单...', 'Inspecting modpack manifest...') }}
        </div>

        <div v-else class="space-y-3">
          <div class="card-subtle space-y-1.5 p-3.5 text-xs">
            <div class="flex justify-between">
              <span class="text-muted">{{ tr('格式', 'Format') }}</span>
              <span class="font-mono font-medium uppercase">
                {{ inspection?.modpack_type ?? 'archive' }} ({{ inspection?.archive_format }})
              </span>
            </div>
            <div v-if="inspection?.minecraft_version" class="flex justify-between">
              <span class="text-muted">Minecraft</span>
              <span class="font-mono font-semibold pigment-text">
                {{ inspection.minecraft_version }}
                <template v-if="inspection.loader"> · {{ inspection.loader }}</template>
              </span>
            </div>
            <div class="flex justify-between">
              <span class="text-muted">{{ tr('文件数', 'Files') }}</span>
              <span class="font-mono">{{ inspection?.file_count ?? 0 }}</span>
            </div>
          </div>

          <div>
            <label class="mb-1.5 block text-xs font-medium text-muted">
              {{ tr('实例名称', 'Instance Name') }}
            </label>
            <input v-model="customName" class="input-base" />
          </div>

          <div class="truncate font-mono text-[11px] text-faint" :title="archivePath">
            {{ archivePath }}
          </div>
        </div>

        <div class="mt-5 flex justify-end gap-2">
          <button class="btn-secondary" :disabled="installing" @click="emit('close')">
            {{ tr('取消', 'Cancel') }}
          </button>
          <button class="btn-primary" :disabled="inspecting || installing" @click="confirmInstall">
            <Loader2 v-if="installing" class="h-4 w-4 animate-spin" />
            {{ installing ? tr('正在安装...', 'Installing...') : tr('确认安装', 'Install Now') }}
          </button>
        </div>
      </div>
    </div>
  </div>
</template>
