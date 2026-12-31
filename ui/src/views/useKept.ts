import { onMounted, onUnmounted, ref, watch } from 'vue'
import { askDeleteKept, readKept, standingWords, type Kept } from '../standing'
import type { RadioError, RadioTransport } from '../transport'

/** Turns between two reads while nothing was asked: once a minute. */
const readEach = 12

/** What this computer keeps of networks that are gone, read again when `listed` changes, and not before Radio listed any. */
export function useKept(transport: RadioTransport, listed: () => string | null) {
  const kept = ref<Kept[]>([])
  const error = ref<string | null>(null)
  /** The networks Radio was asked to delete. One goes with its entry. */
  const asked = ref(new Set<string>())
  const busy = ref<string | null>(null)
  const refused = ref<{ network: string; words: string } | null>(null)
  let turns = 0
  /** Only the newest read counts. */
  let run = 0
  let stopped = false
  let timer: ReturnType<typeof setInterval> | undefined

  async function read(): Promise<void> {
    const mine = ++run
    turns = 0
    try {
      const list = await readKept(transport)
      if (stopped || mine !== run) return
      kept.value = list
      error.value = null
      for (const network of asked.value) if (!list.some(item => item.network === network)) asked.value.delete(network)
    } catch (reason) { if (!stopped && mine === run) error.value = (reason as RadioError).message }
  }
  async function ask(network: string): Promise<void> {
    if (busy.value !== null) return
    busy.value = network
    refused.value = null
    try {
      await askDeleteKept(transport, network)
      asked.value.add(network)
    } catch (reason) { refused.value = { network, words: standingWords(reason, 'that network') } }
    finally { busy.value = null }
  }
  function close(network: string): void { asked.value.delete(network) }
  watch(listed, now => { if (now !== null) void read() }, { immediate: true })
  onMounted(() => { timer = setInterval(() => { if (listed() !== null && (++turns >= readEach || asked.value.size)) void read() }, 5000) })
  onUnmounted(() => { stopped = true; clearInterval(timer) })
  return { kept, error, asked, busy, refused, ask, close }
}
