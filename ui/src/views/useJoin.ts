import { computed, onUnmounted, reactive, ref, watch } from 'vue'
import { askToJoin, joinRefusalWords, readCode, relayNotMarked, unanswered, wholeCode, type Joined } from '../joining'
import { RadioError, type RadioTransport } from '../transport'

/** Minutes before each new ask while nobody has let this computer in. Radio does nothing else while it asks, so ever more seldom. */
const waits = [1, 2, 4, 8, 15]

/** One join at a time. It lives as long as the screen, so it goes on while the person looks at another tab. The code is kept here alone, and no longer than it can be used. */
/** `shown` is whether the person is on the tab that has the join. */
export function useJoin(transport: RadioTransport, joined: () => void, shown: () => boolean = () => true) {
  /** Whether the join stands there in place of the networks. */
  const open = ref(false)
  const code = ref('')
  const name = ref('')
  const asking = ref(false)
  /** Whether the network has the ask, and nobody has let this computer in yet. */
  const waiting = ref(false)
  /** Whether nobody answered the last ask while waiting. */
  const silent = ref(false)
  /** Minutes until the next ask. */
  const again = ref(0)
  const error = ref<string | null>(null)
  /** Whether Radio refused a relay of the network. */
  const relayRefused = ref(false)
  const network = ref<Joined | null>(null)
  const invite = computed(() => readCode(wholeCode(code.value)))
  let asks = 0
  let stopped = false
  let timer: ReturnType<typeof setTimeout> | undefined

  /** What there is to say of the join to a person who looks at something else. */
  const news = computed(() => waiting.value ? 'waiting' : network.value ? 'joined' : error.value !== null || relayRefused.value ? 'ended' : null)

  function clear(): void { error.value = null; relayRefused.value = false }
  watch([code, name], clear, { flush: 'sync' })
  function forget(): void { code.value = ''; name.value = '' }
  function wait(nobody: boolean): void {
    waiting.value = true
    silent.value = nobody
    again.value = waits[Math.min(asks++, waits.length - 1)]!
    timer = setTimeout(ask, again.value * 60_000)
  }
  async function ask(): Promise<void> {
    if (asking.value || invite.value === null) return
    clearTimeout(timer)
    asking.value = true
    clear()
    // A personal network's computers go by their own names.
    const called = invite.value.kind === 'personal' ? '' : name.value.trim()
    try {
      const answer = await askToJoin(transport, wholeCode(code.value), called || undefined)
      if (stopped) return
      if (answer === null) { wait(false); return }
      waiting.value = false
      network.value = answer
      forget()
      joined()
    } catch (reason) {
      if (stopped) return
      const failure = reason as RadioError
      if (waiting.value && unanswered(failure)) { wait(true); return }
      waiting.value = false
      // Out of sight, nobody is there to try the same code again.
      if (!open.value || !shown()) forget()
      relayRefused.value = failure.message === relayNotMarked
      if (!relayRefused.value) {
        error.value = failure.kind === 'unreachable' ? "Radio didn't answer in time. It may have asked or joined all the same, so look at your networks before you try again."
          : failure.kind === 'unreadable' ? "Radio's answer couldn't be read. Look at your networks before you try again." : joinRefusalWords(failure.message)
      }
    } finally { asking.value = false }
  }
  function start(): void { asks = 0; void ask() }
  function show(): void { open.value = true }
  /** Puts the join out of sight. One that waits, or that Radio is sending, goes on. */
  function close(): void {
    open.value = false
    if (!waiting.value && !asking.value) { network.value = null; forget(); clear() }
  }
  function stop(): void { if (asking.value) return; clearTimeout(timer); waiting.value = false; close() }
  onUnmounted(() => { stopped = true; clearTimeout(timer); forget() })
  return reactive({ open, code, name, invite, asking, waiting, silent, again, error, relayRefused, network, news, start, ask, show, close, stop })
}
export type Join = ReturnType<typeof useJoin>
