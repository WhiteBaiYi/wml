import { invoke } from '@tauri-apps/api/core'

export interface CoreNotice {
  level: 'info' | 'warning'
  code: string
  params?: Record<string, string>
}

export interface CoreResponse<T> {
  schema_version: number
  module: string
  action: string
  ok: boolean
  data: T
  notices?: CoreNotice[]
}

export interface CoreError {
  schema_version: number
  ok: boolean
  code: string
  exit_code: number
  params?: Record<string, string>
  detail: string
}

export interface DownloadFailureDetail {
  label: string
  url: string
  attempts: number
  error: CoreError
}

export type CoreEvent =
  | { event: 'stage_started'; step: number; total: number; code: string; params?: Record<string, string> }
  | {
      event: 'transfer_progress'
      task_id: number
      label: string
      downloaded_bytes: number
      total_bytes?: number
      speed_bps: number
      attempt: number
      max_attempts: number
      finished: boolean
    }
  | {
      event: 'batch_started'
      batch_id: number
      stage_kind: string
      total_items: number
      total_bytes?: number
      concurrency: number
    }
  | {
      event: 'worker_slot_updated'
      batch_id: number
      slot: number
      label: string
      downloaded_bytes: number
      total_bytes?: number
      speed_bps: number
      attempt: number
      max_attempts: number
    }
  | { event: 'worker_slot_cleared'; batch_id: number; slot: number }
  | {
      event: 'batch_progress'
      batch_id: number
      completed_items: number
      total_items: number
      downloaded_bytes: number
      total_bytes?: number
      speed_bps: number
      eta_secs?: number
      failed_items: number
      retrying_items: number
    }
  | {
      event: 'batch_finished'
      batch_id: number
      stage_kind: string
      downloaded_items: number
      cached_items: number
      failed_items: number
      total_bytes: number
      elapsed_ms: number
      failures?: DownloadFailureDetail[]
    }
  | { event: 'item_completed'; code: string; params?: Record<string, string> }
  | { event: 'notice'; level: 'info' | 'warning'; code: string; params?: Record<string, string> }
  | { event: 'device_code_prompt'; verification_uri: string; user_code: string }
  | { event: 'game_log_line'; stream: 'stdout' | 'stderr'; line: string }
  | { event: 'finished'; code: string; params?: Record<string, string> }

export interface GameLifecycleEvent {
  state: 'launching' | 'running' | 'stopped' | 'crashed'
  instance: string
  exit_code?: number
  bundle_path?: string
  error?: CoreError
}

export interface Config {
  language: 'auto' | 'zh' | 'en'
  data_dir?: string
  max_memory_mb: number
  min_memory_mb: number
  extra_jvm_args: string[]
  isolate_versions: boolean
  show_game_log: boolean
  max_concurrent_downloads: number
  connect_timeout_secs: number
  read_timeout_secs: number
  download_retries: number
  progress_slots: number
  window_width?: number
  window_height?: number
  fullscreen: boolean
  msa_client_id?: string
  curseforge_api_key?: string
  java: {
    selection: string
    auto_download: boolean
  }
  native_libs: {
    lwjgl: string
    lwjgl_path?: string
    openal: string
    openal_path?: string
  }
}

export interface PathsInfo {
  config_dir: string
  config_file: string
  data_dir: string
  versions_dir: string
  libraries_dir: string
  assets_dir: string
  runtimes_dir: string
  skins_dir: string
  cache_dir: string
  logs_dir: string
  secrets_dir: string
}

export interface Instance {
  id: number
  name: string
  aliases?: string[]
  state: 'ready' | 'installing' | 'failed'
  minecraft_version: string
  loader: 'vanilla' | 'fabric' | 'quilt' | 'forge' | 'neoforge'
  loader_version?: string
  version_id: string
  isolated: boolean
  created_at: string
  last_played?: string
}

export interface AccountSummary {
  username: string
  uuid: string
  expires_at: string
  ownership_verified: boolean
  storage: string
}

export interface RunningGameSnapshot {
  running: boolean
  instance?: string
}

export interface BootstrapData {
  version: string
  os: string
  arch: string
  config: Config
  paths: PathsInfo
  selected_instance?: string
  instances: Instance[]
  selected_account?: string
  accounts: AccountSummary[]
  running_game: RunningGameSnapshot
}

export interface InstanceConfig {
  java?: { selection: string; auto_download?: boolean }
  max_memory_mb?: number
  min_memory_mb?: number
  extra_jvm_args?: string[]
  isolated?: boolean
  game_dir?: string
  window_width?: number
  window_height?: number
  fullscreen?: boolean
  fullscreen_width?: number
  fullscreen_height?: number
  graphics_backend?: 'default' | 'vulkan' | 'opengl' | string
  vulkan_validation?: boolean
  render_debug_labels?: boolean
  demo?: boolean
  disable_multiplayer?: boolean
  disable_chat?: boolean
  jfr_profile?: boolean
  proxy_host?: string
  proxy_port?: number
  extra_game_args?: string[]
  native_libs?: {
    lwjgl?: string
    lwjgl_path?: string
    openal?: string
    openal_path?: string
  }
  quick_play?: {
    qpLogFile?: string
    qpWorld?: string
    qpServerAddress?: string
    qpRealmsID?: string
  }
}

export interface InstanceDetailData {
  instance: Instance
  selected: boolean
  instance_dir: string
  game_dir: string
  effective_java: string
  effective_max_memory_mb: number
  effective_min_memory_mb: number
  effective_isolated: boolean
  instance_config: InstanceConfig
  content: {
    mods_total: number
    mods_enabled: number
    worlds: number
    servers: number
    resource_packs: number
    shader_packs: number
  }
  pending_mods: number
  detected_system_lwjgl?: string
  detected_system_openal?: string
}

export interface InstalledMod {
  name: string
  slug?: string
  version_number?: string
  enabled: boolean
  source: 'modrinth' | 'local'
  filename: string
  base_filename: string
}

export interface ManualCurseForgeMod {
  project_id: number
  file_id: number
  name: string
  file_name?: string
  target_dir: string
  download_page_url: string
}

export interface ModSearchResult {
  project_id: string
  slug: string
  title: string
  description: string
  downloads: number
  categories?: string[]
  icon_url?: string
}

export interface ModSearchPage {
  total_hits: number
  offset: number
  limit: number
  hits: ModSearchResult[]
}

export interface ModUpdateStatus {
  name: string
  current_version: string
  latest_version: string
  update_available: boolean
  updated: boolean
}

export interface PendingModsReport {
  total: number
  satisfied: number
  remaining: number
  newly_imported: number
}

export interface WorldInfo {
  folder: string
  name: string
  game_mode?: string
  hardcore: boolean
  mc_version?: string
  last_played_ms?: number
  has_level_dat: boolean
  file_count: number
  size_bytes: number
}

export interface ServerEntry {
  index: number
  name: string
  ip: string
  accept_textures?: boolean
}

export interface ContentPackEntry {
  kind: 'resourcepack' | 'shaderpack'
  name: string
  slug?: string
  version_number?: string
  enabled: boolean
  source: string
  filename: string
  size_bytes: number
}

export interface RemoteSkinInfo {
  id: string
  state: string
  url: string
  variant: 'classic' | 'slim'
}

export interface RemoteCapeInfo {
  id: string
  state: string
  url: string
  alias: string
  active: boolean
}

export interface MinecraftSkinProfile {
  id: string
  name: string
  active_skin?: RemoteSkinInfo
  skins: RemoteSkinInfo[]
  capes: RemoteCapeInfo[]
}

export interface SkinProfileData {
  profile: MinecraftSkinProfile
  active_skin_data_url?: string
}

export interface WardrobeSkinItem {
  id: string
  name: string
  variant: 'classic' | 'slim'
  file_name: string
  width: number
  height: number
  created_at: string
  data_url: string
}

export interface DiscoveredJava {
  source: 'managed' | 'system'
  component?: string
  path: string
  major_version: number
  raw_version: string
}

export interface DoctorCheck {
  id: string
  status: 'pass' | 'warn' | 'fail'
  value: string
  params?: Record<string, string>
}

export interface DoctorReport {
  healthy: boolean
  passed: number
  warnings: number
  failures: number
  checks: DoctorCheck[]
}

export interface ModpackInspection {
  archive_format: string
  modpack_type: string
  name: string
  version?: string
  minecraft_version?: string
  loader?: string
  loader_version?: string
  file_count: number
}

export interface VersionCatalogItem {
  id: string
  kind: string
  release_time: string
}

export interface BackgroundInfo {
  kind: 'default' | 'image' | 'video'
  url?: string | null
  file_name?: string | null
}

export interface LoaderUpgradeCheck {
  instance: string
  loader: string
  current_version?: string
  target_version: string
  up_to_date: boolean
}

export interface LaunchPreflightIssue {
  code:
    | 'instance_not_ready'
    | 'no_account'
    | 'java_missing'
    | 'java_too_old'
    | 'pending_curseforge_mods'
    | 'low_memory'
    | 'invalid_native_lib'
    | string
  severity: 'blocking' | 'warning'
  required_java_major?: number
  found_java_major?: number
  suggested_java_component?: string
  pending_mods_count?: number
  max_memory_mb?: number
  detail?: string
}

export interface LaunchPreflightReport {
  ok: boolean
  instance_name: string
  minecraft_version: string
  loader: string
  required_java_major: number
  issues: LaunchPreflightIssue[]
}

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const resp = await invoke<CoreResponse<T>>(cmd, args)
  return resp.data
}

export const api = {
  bootstrap: () => call<BootstrapData>('app_bootstrap'),
  cfgSet: (key: string, value: string) => call<Config>('cfg_set', { key, value }),
  openPath: (path: string, createIfMissing = false) =>
    call<boolean>('open_path_in_os', { path, createIfMissing }),

  instList: () => call<Instance[]>('inst_list'),
  instInfo: (target: string) => call<InstanceDetailData>('inst_info', { target }),
  instUse: (target: string) => call<Instance>('inst_use', { target }),
  instInspectModpack: (archivePath: string) =>
    call<ModpackInspection>('inst_inspect_modpack', { archivePath }),
  instAdd: (payload: Record<string, unknown>) =>
    call<{ instance: Instance; warnings: string[]; pending_mods: ManualCurseForgeMod[] }>('inst_add', {
      payload,
    }),
  instSet: (target: string, payload: Record<string, unknown>) =>
    call<InstanceConfig>('inst_set', { target, payload }),
  instCheckUpgrade: (target: string) => call<LoaderUpgradeCheck>('inst_check_upgrade', { target }),
  instUpgrade: (target: string, loaderVersion?: string) =>
    call<{ new_version: string; changed: boolean }>('inst_upgrade', { target, loaderVersion }),
  instRemove: (target: string) => call<string>('inst_remove', { target }),
  instExportMrpack: (args: {
    target: string
    outputPath: string
    name?: string
    packVersion?: string
    summary?: string
    includeLocal: boolean
    includeSaves: boolean
  }) => call<{ output_path: string; indexed_files: number; override_files: number }>('inst_export_mrpack', args),
  instSearchVersions: (args: { snapshots?: boolean; old?: boolean; loader?: string; mc?: string }) =>
    call<VersionCatalogItem[]>('inst_search_versions', args),
  instPreflight: (target: string) => call<LaunchPreflightReport>('inst_preflight', { target }),
  instLaunch: (target: string, allowIncompatibleJava = false) =>
    call<RunningGameSnapshot>('inst_launch', { target, allowIncompatibleJava }),
  instStop: () => call<boolean>('inst_stop'),
  taskCancel: () => call<boolean>('task_cancel'),

  modList: (target: string) =>
    call<{ instance: string; mods: InstalledMod[]; pending_mods: ManualCurseForgeMod[] }>('mod_list', {
      target,
    }),
  modSearch: (target: string, query: string, offset = 0, limit = 15) =>
    call<ModSearchPage>('mod_search', { target, query, offset, limit }),
  modAdd: (target: string, mods: string[], installDeps = true) =>
    call<{ installed: unknown[]; skipped_existing: string[]; failed_targets: { target: string; reason: string }[] }>(
      'mod_add',
      { target, mods, installDeps },
    ),
  modUpdate: (target: string, checkOnly: boolean, name?: string) =>
    call<ModUpdateStatus[]>('mod_update', { target, checkOnly, name }),
  modToggle: (target: string, name: string, enabled: boolean) =>
    call<InstalledMod>('mod_toggle', { target, name, enabled }),
  modRemove: (target: string, name: string) => call<InstalledMod>('mod_remove', { target, name }),
  modPendingSync: (target: string, extraDir?: string) =>
    call<PendingModsReport>('mod_pending_sync', { target, extraDir }),

  worldList: (target: string) => call<WorldInfo[]>('world_list', { target }),
  worldExport: (target: string, world: string, outputPath?: string) =>
    call<string>('world_export', { target, world, outputPath }),
  worldRemove: (target: string, world: string) => call<WorldInfo>('world_remove', { target, world }),

  serverList: (target: string) => call<ServerEntry[]>('server_list', { target }),
  serverAdd: (target: string, name: string, address: string, textures: string) =>
    call<ServerEntry>('server_add', { target, name, address, textures }),
  serverRemove: (target: string, query: string) => call<ServerEntry>('server_remove', { target, query }),

  packList: (target: string, kind: 'resourcepack' | 'shader') =>
    call<ContentPackEntry[]>('pack_list', { target, kind }),
  packSearch: (target: string, kind: 'resourcepack' | 'shader', query: string, offset = 0, limit = 15) =>
    call<ModSearchPage>('pack_search', { target, kind, query, offset, limit }),
  packAdd: (target: string, kind: 'resourcepack' | 'shader', packs: string[]) =>
    call<{ installed: ContentPackEntry[]; failed: { target: string; reason: string }[] }>('pack_add', {
      target,
      kind,
      packs,
    }),
  packToggle: (target: string, kind: 'resourcepack' | 'shader', name: string, enabled: boolean) =>
    call<ContentPackEntry>('pack_toggle', { target, kind, name, enabled }),
  packRemove: (target: string, kind: 'resourcepack' | 'shader', name: string) =>
    call<ContentPackEntry>('pack_remove', { target, kind, name }),

  authLogin: () => call<AccountSummary>('auth_login'),
  authUse: (account: string) => call<string>('auth_use', { account }),
  authLogout: (account: string) => call<string>('auth_logout', { account }),
  authRefresh: (account?: string) => call<string>('auth_refresh', { account }),

  skinProfile: (forceRefresh = false) =>
    call<SkinProfileData>('skin_profile', { forceRefresh }),
  skinUpload: (pngPath: string, variant: 'classic' | 'slim') =>
    call<SkinProfileData>('skin_upload', { pngPath, variant }),
  skinReset: () => call<SkinProfileData>('skin_reset'),
  capeSet: (capeId: string) => call<MinecraftSkinProfile>('cape_set', { capeId }),
  capeHide: () => call<MinecraftSkinProfile>('cape_hide'),
  wardrobeList: () => call<WardrobeSkinItem[]>('wardrobe_list'),
  wardrobeImport: (pngPath: string, variant: 'classic' | 'slim', name?: string) =>
    call<WardrobeSkinItem>('wardrobe_import', { pngPath, variant, name }),
  wardrobeRemove: (id: string) => call<string>('wardrobe_remove', { id }),
  wardrobeApply: (id: string) => call<SkinProfileData>('wardrobe_apply', { id }),

  javaList: (forceRefresh = false) =>
    call<{ default_selection: string; auto_download: boolean; runtimes: DiscoveredJava[] }>('java_list', {
      forceRefresh,
    }),
  javaAdd: (spec: string) => call<{ component: string; version_name: string }>('java_add', { spec }),
  javaUse: (spec: string) => call<string>('java_use', { spec }),
  javaRemove: (spec: string) => call<string>('java_remove', { spec }),

  logExport: (outputPath?: string, instance?: string) =>
    call<string>('log_export', { outputPath, instance }),
  logClean: (keep = 10) => call<{ deleted_files: number; freed_bytes: number }>('log_clean', { keep }),
  toolsDoctor: () => call<DoctorReport>('tools_doctor'),
  bgGet: () => call<BackgroundInfo>('bg_get'),
  bgSet: (imagePath: string | null) => call<BackgroundInfo>('bg_set', { imagePath }),
}

export function extractErrorMessage(err: unknown): string {
  if (typeof err === 'string') return err
  if (err && typeof err === 'object') {
    const e = err as Partial<CoreError> & { message?: string }
    if (e.detail) return e.detail
    if (e.message) return e.message
  }
  return String(err)
}

export function formatBytes(bytes: number): string {
  if (!bytes || bytes <= 0) return '0 B'
  const units = ['B', 'KiB', 'MiB', 'GiB']
  let val = bytes
  let idx = 0
  while (val >= 1024 && idx < units.length - 1) {
    val /= 1024
    idx++
  }
  return idx === 0 ? `${Math.round(val)} B` : `${val.toFixed(1)} ${units[idx]}`
}

export function formatEta(secs?: number): string {
  if (secs === undefined || secs === null || !Number.isFinite(secs)) return '--:--'
  const s = Math.max(0, Math.round(secs))
  const m = Math.floor(s / 60)
  const r = s % 60
  return `${String(m).padStart(2, '0')}:${String(r).padStart(2, '0')}`
}
