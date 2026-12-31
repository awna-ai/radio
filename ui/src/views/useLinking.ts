import { ref, watch, type Ref } from 'vue'
import { apart } from '../networks'
import { asksFirst, linkRefusalWords, standing, takeStep, type LinkStep } from '../linking'
import type { RadioTransport } from '../transport'
import type { NetworkDetail } from './useNetworks'

/** What became of a step. `asked` stays until the links read otherwise, since Radio tells no app of a Cancel. `shows` is false where a yes changes nothing this screen reads. */
export interface StepState { network: string; step: LinkStep; busy: boolean; asked: boolean; shows: boolean; before: string; /** When, in milliseconds. */ at: number; error: string | null }
/** How long the links are read at each poll for a yes, in milliseconds. Radio's alert closes after two minutes, but others may stand before it. */
const awaited = 600_000
export type Linking = ReturnType<typeof useLinking>

/** The steps the person took on the links of every network, for as long as the view is open. */
export function useLinking(transport: RadioTransport, details: Ref<Map<string, NetworkDetail>>, readAgain: (network: string) => void) {
  const states = ref(new Map<string, StepState>())
  /** One of each kind for each thing it is about. A mark has one place, whichever way it goes. */
  function key(network: string, step: LinkStep): string { return [network, step.kind, step.kind === 'ask' ? step.other : step.kind === 'cancel' ? step.to : step.entry, 'computer' in step ? step.computer : ''].join(' ') }
  function now(network: string, step: LinkStep): string | null {
    const detail = details.value.get(network)
    return detail?.links && detail.asks ? standing(step, detail.links, detail.asks) : null
  }
  function of(network: string, step: LinkStep): Readonly<StepState> | undefined { return states.value.get(key(network, step)) }
  async function take(network: string, label: string, step: LinkStep): Promise<void> {
    const at = key(network, step)
    if (states.value.get(at)?.busy) return
    const before = now(network, step) ?? ''
    // Asked again, an ask looks as it did.
    const state: StepState = { network, step, busy: true, asked: false, shows: !(step.kind === 'ask' && before === 'asked'), before, at: Date.now(), error: null }
    states.value.set(at, state)
    try {
      await takeStep(transport, network, step)
      // The next poll reads them, and each one after it while the person is asked.
      if (asksFirst(step)) { states.value.set(at, { ...state, busy: false, asked: true }); return }
      states.value.delete(at)
    } catch (reason) { states.value.set(at, { ...state, busy: false, error: linkRefusalWords(reason, step, apart(label)) }) }
    readAgain(network)
  }
  function close(network: string, step: LinkStep): void { states.value.delete(key(network, step)) }
  /** The networks whose links may change by an answer of the person's. */
  function waiting(): Set<string> { return new Set([...states.value.values()].filter(state => state.asked && state.shows && Date.now() - state.at < awaited).map(state => state.network)) }
  watch(details, () => {
    for (const [at, state] of states.value) {
      if (!details.value.has(state.network)) { states.value.delete(at); continue }
      const reads = now(state.network, state.step)
      if (!state.busy && reads !== null && reads !== state.before) states.value.delete(at)
    }
  }, { deep: true })
  return { of, take, close, waiting }
}
