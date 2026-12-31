import { onUnmounted, ref, watch } from 'vue'
import { askRelayMark, readRelayMarks, readRelays, relayMark, relayMarkWords } from '../relays'
import type { RadioError, RadioTransport } from '../transport'

/** What was asked of one relay's mark. `asked` stays until the mark reads so, since Radio tells no app of a Cancel. */
export interface RelayState { busy: boolean; asked: boolean | null; error: string | null }
export type Relays = ReturnType<typeof useRelays>
const untouched: Readonly<RelayState> = { busy: false, asked: null, error: null }

/** The relays of the network the person looks at, null for none, and the person's marks. A mark is of the relay, whichever network names it. */
export function useRelays(transport: RadioTransport, network: () => string | null) {
  /** Null until Radio has listed them. */
  const relays = ref<string[] | null>(null)
  const error = ref<string | null>(null)
  const marks = ref<Set<string> | null>(null)
  const marksError = ref<string | null>(null)
  const states = ref(new Map<string, RelayState>())
  /** Goes up with each network, so an answer about the one before is dropped. */
  let turn = 0
  let timer: ReturnType<typeof setTimeout> | undefined

  function of(url: string): Readonly<RelayState> { return states.value.get(relayMark(url)) ?? untouched }
  function marked(url: string): boolean { return marks.value?.has(relayMark(url)) ?? false }
  function took(now: Set<string>): void {
    const before = marks.value
    marks.value = now
    for (const [mark, { busy, asked }] of states.value) {
      if (!busy && (now.has(mark) === asked || (before !== null && now.has(mark) !== before.has(mark)))) states.value.delete(mark)
    }
  }
  async function poll(id: string): Promise<void> {
    const mine = turn
    const [list, known] = await Promise.allSettled([readRelays(transport, id), readRelayMarks(transport)])
    if (mine !== turn) return
    if (list.status === 'fulfilled') relays.value = list.value
    error.value = list.status === 'fulfilled' ? null : (list.reason as RadioError).message
    if (known.status === 'fulfilled') took(known.value)
    marksError.value = known.status === 'fulfilled' ? null : (known.reason as RadioError).message
    timer = setTimeout(poll, 5000, id)
  }
  async function ask(url: string, known: boolean): Promise<void> {
    const mark = relayMark(url)
    if (of(url).busy) return
    states.value.set(mark, { ...of(url), busy: true, error: null })
    try {
      await askRelayMark(transport, url, known)
      states.value.set(mark, { busy: false, asked: known, error: null })
    } catch (reason) { states.value.set(mark, { ...of(url), busy: false, error: relayMarkWords(reason) }) }
  }
  function close(url: string): void { states.value.set(relayMark(url), { ...of(url), asked: null, error: null }) }
  watch(network, id => {
    turn++
    clearTimeout(timer)
    relays.value = null
    error.value = null
    marksError.value = null
    // What Radio refused a while ago says nothing of now. What it still asks does.
    for (const state of states.value.values()) state.error = null
    if (id !== null) void poll(id)
  }, { immediate: true })
  onUnmounted(() => { turn++; clearTimeout(timer) })
  return { relays, error, marks, marksError, of, marked, ask, close }
}
