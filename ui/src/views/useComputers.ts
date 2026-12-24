import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { callRadio, noNetwork, readAbout, readComputers, RadioError, type Computer, type RadioTransport } from '../transport'
import { readDeliveries, type Delivery } from '../computers'

export function useComputers(transport: RadioTransport, apps: () => string[], changed: () => void) {
  const computers = ref<Computer[] | null>(null)
  const name = ref<string | null>(null)
  const alone = ref(false)
  const error = ref<RadioError | null>(null)
  const actionError = ref<{ message: string; warning: boolean } | null>(null)
  const busy = ref(false)
  const confirming = ref<string | null>(null)
  const now = ref(Date.now() / 1000)
  const filesError = ref<string | null>(null)
  const arrivals = ref(new Map<string, Delivery[]>())
  const cursors = new Map<string, number>()
  const files = computed(() => [...arrivals.value].filter(([app]) => apps().includes(app))
    .flatMap(([app, entries]) => entries.map(entry => ({ ...entry, app })))
    .sort((a, b) => b.at - a.at || b.id - a.id).slice(0, 20))
  const alert = computed(() => actionError.value?.message ?? (computers.value !== null ? error.value?.message ?? null : null))
  const warning = computed(() => actionError.value?.warning ?? error.value?.message.startsWith('still telling the other computers') ?? false)
  let stopped = false
  let running = false
  let named = false
  let rerun = false
  let timer: ReturnType<typeof setTimeout> | undefined

  async function readFiles(): Promise<void> {
    let failure: string | null = null
    for (const app of new Set(apps())) {
      if (stopped) return
      try {
        let cursor = cursors.get(app) ?? 0
        let incoming: Delivery[] = []
        for (let pages = 0; pages < 20 && !stopped; pages++) {
          const page = await readDeliveries(transport, app, cursor)
          if (stopped) return
          incoming = incoming.concat(page).sort((a, b) => b.id - a.id).slice(0, 50)
          const highest = Math.max(cursor, ...page.map(entry => entry.id))
          if (page.length < 500 || highest <= cursor) { cursor = highest; break }
          cursor = highest
        }
        if (stopped) return
        if (!apps().includes(app)) continue
        const combined = [...(arrivals.value.get(app) ?? []), ...incoming]
        arrivals.value.set(app, [...new Map(combined.map(entry => [entry.id, entry])).values()].sort((a, b) => b.id - a.id).slice(0, 50))
        cursors.set(app, cursor)
      } catch (reason) {
        const failureReason = reason as RadioError
        if (failureReason.kind !== 'refused' || !['the app is not registered', 'the link is not set up'].includes(failureReason.message)) failure = failureReason.message
      }
    }
    if (!stopped) filesError.value = failure
  }
  async function cycle(): Promise<void> {
    if (stopped) return
    if (running) { rerun = true; return }
    clearTimeout(timer)
    running = true
    try {
      const answer = await readComputers(transport).catch((reason: RadioError) => {
        if (reason.message !== noNetwork) throw reason
        return null
      })
      if (!stopped) {
        alone.value = answer === null
        if (alone.value) actionError.value = null
        computers.value = answer ?? []
        error.value = null
        if (!computers.value.some(computer => computer.id === confirming.value && computer.state === 'accepted')) confirming.value = null
      }
    } catch (reason) { if (!stopped) error.value = reason as RadioError }
    if (!named && !stopped) {
      try { const about = await readAbout(transport); if (!stopped) { name.value = about.name; named = true } } catch { /* the host's word stands in until about answers */ }
    }
    await readFiles()
    running = false
    if (!stopped) {
      now.value = Date.now() / 1000
      timer = setTimeout(cycle, rerun ? 0 : 5000)
      rerun = false
    }
  }
  async function act(computer: Computer, op: string): Promise<void> {
    if (busy.value || stopped) return
    busy.value = true
    actionError.value = null
    confirming.value = null
    try { await callRadio(transport, op, { computer: computer.id }) }
    catch (reason) {
      const message = (reason as RadioError).message
      if (!stopped) actionError.value = { message: `${computer.name ?? `${computer.id.slice(0, 12)}…`}: ${message}`, warning: message.startsWith('still telling the other computers') }
    } finally {
      if (!stopped) { busy.value = false; void cycle(); changed() }
    }
  }
  watch(() => JSON.stringify(apps()), () => {
    for (const app of cursors.keys()) {
      if (!apps().includes(app)) { cursors.delete(app); arrivals.value.delete(app) }
    }
    void cycle()
  })
  onMounted(cycle)
  onUnmounted(() => { stopped = true; clearTimeout(timer) })
  return { computers, alone, name, error, alert, warning, busy, confirming, now, files, filesError, act }
}
