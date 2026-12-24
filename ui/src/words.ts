import { inject, provide, type InjectionKey } from 'vue'

/** The host's names for things the package does not name itself. */
export interface RadioWords {
  /** The tab's plural and singular names for deliberations. */
  deliberations: string
  deliberation: string
  /** How the header names the computer it runs on. */
  thisComputer: string
  /** The name the person's posts carry, as the host knows the person. */
  person: string
  /** Where the host's person turns Radio off, as a phrase that follows 'use' (for example 'Services in the app'). */
  offSwitch?: string
  /** Where the host's person starts a network, as a phrase that follows 'use' (for example 'Networks in the app'). */
  networkStart?: string
}

export const radioWordsKey: InjectionKey<RadioWords> = Symbol('radio-ui words')

export function provideRadioWords(words: RadioWords): void {
  provide(radioWordsKey, words)
}

export function useRadioWords(): RadioWords {
  const words = inject(radioWordsKey, null)
  if (words === null) throw new Error('radio-ui: no words were provided')
  return words
}
