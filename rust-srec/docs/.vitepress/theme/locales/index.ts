import { computed } from 'vue'
import { useData, withBase } from 'vitepress'
import { en } from './en'
import { zh } from './zh'
import type { DocsMessages, MermaidToolbarMessages } from './types'

export type * from './types'

export const locales: Record<string, DocsMessages> = { en, zh }

export const mermaidToolbarLocales: Record<string, { tooltips: MermaidToolbarMessages }> =
  Object.fromEntries(
    Object.entries(locales).map(([key, messages]) => [key, { tooltips: messages.mermaidToolbar }]),
  )

export function useDocsLocale() {
  const { localeIndex, lang } = useData()

  const localeKey = computed(() => {
    const idx = localeIndex.value
    if (idx && idx in locales) return idx
    const prefix = (lang.value ?? '').split('-')[0].toLowerCase()
    return prefix in locales ? prefix : 'en'
  })

  const t = computed<DocsMessages>(() => locales[localeKey.value] ?? en)

  function localePath(path: string): string {
    return withBase(`/${localeKey.value}${path.startsWith('/') ? path : `/${path}`}`)
  }

  return { localeKey, t, localePath }
}
