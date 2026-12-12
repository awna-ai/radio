import { onMounted, onUnmounted, ref } from 'vue'
import { readLog } from '../log'
import type { RadioError, RadioTransport } from '../transport'

export function useLog(transport: RadioTransport) {
  const lines = ref<string[]>([])
  const loaded = ref(false)
  const error = ref<RadioError | null>(null)
  const now = ref(Date.now() / 1000)
  let cursor: number | undefined
  let stopped = false
  let timer: ReturnType<typeof setTimeout> | undefined
  async function cycle(): Promise<void> {
    try {
      for (let pages = 0; pages < 10 && !stopped; pages++) {
        const page = await readLog(transport, cursor)
        if (stopped) return
        lines.value = (page.reset ? page.lines : lines.value.concat(page.lines)).slice(-1000)
        loaded.value = true; error.value = null
        cursor = page.cursor
        if (!page.more) break
      }
    } catch (reason) { if (!stopped) error.value = reason as RadioError }
    finally {
      if (!stopped) { now.value = Date.now() / 1000; timer = setTimeout(cycle, 5000) }
    }
  }
  onMounted(cycle)
  onUnmounted(() => { stopped = true; clearTimeout(timer) })
  return { lines, loaded, error, now }
}
