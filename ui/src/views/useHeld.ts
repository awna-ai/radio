import { onMounted, onUnmounted, ref, watch, type Ref } from 'vue'
import { readHeld, type HeldWrite } from '../held'
import type { RadioError, RadioTransport } from '../transport'

/** What waits for the person's review, read again each time `now` moves: once a poll. */
export function useHeld(transport: RadioTransport, now: Ref<number>) {
  const held = ref<HeldWrite[]>([])
  /** Why it can't be read, or null. What was read before stays. */
  const heldError = ref<string | null>(null)
  let reading = false
  let stopped = false
  async function read(): Promise<void> {
    // One at a time, so a slow answer never takes the place of a newer one.
    if (reading) return
    reading = true
    try {
      const list = await readHeld(transport)
      if (stopped) return
      held.value = list
      heldError.value = null
    } catch (reason) {
      if (!stopped) heldError.value = (reason as RadioError).message
    } finally { reading = false }
  }
  onMounted(read)
  watch(now, read)
  onUnmounted(() => { stopped = true })
  return { held, heldError }
}
