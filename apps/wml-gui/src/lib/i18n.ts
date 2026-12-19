import { computed, ref } from 'vue'

export type UiLang = 'zh' | 'en'

export const uiLang = ref<UiLang>('zh')

export function resolveUiLang(setting: 'auto' | 'zh' | 'en'): UiLang {
  if (setting === 'zh') return 'zh'
  if (setting === 'en') return 'en'
  const nav = (navigator.language || 'zh').toLowerCase()
  return nav.startsWith('zh') ? 'zh' : 'en'
}

export const isZh = computed(() => uiLang.value === 'zh')

export function tr(zh: string, en: string): string {
  return uiLang.value === 'zh' ? zh : en
}
