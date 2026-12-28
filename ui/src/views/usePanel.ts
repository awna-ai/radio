import { computed, onMounted, onUnmounted, ref } from 'vue'
import { readMessages, readPanel, readRooms, type Message, type PanelState } from '../rooms'
import { readResult, type PanelResult } from '../results'
import { groupRounds } from '../panels'
import { RadioError, type RadioTransport } from '../transport'

export function usePanel(transport: RadioTransport, room: string, person: () => string) {
  const panel = ref<PanelState | null>(null)
  const messages = ref<Message[]>([])
  const result = ref<PanelResult | null>(null)
  const title = ref(room)
  const created = ref<number | null>(null)
  const loading = ref(true)
  const error = ref<RadioError | null>(null)
  const conversationError = ref<string | null>(null)
  const now = ref(Date.now() / 1000)
  const groups = computed(() => panel.value ? groupRounds(messages.value, panel.value) : [])
  let loaded = false
  let knownTitle = false
  let titleAttempts = 0
  let signature: string | undefined
  let stopped = false
  let generation = 0
  let running = false
  let rerun = false
  let timer: ReturnType<typeof setTimeout> | undefined
  async function cycle(): Promise<void> {
    if (stopped) return
    if (running) { rerun = true; return }
    clearTimeout(timer)
    running = true
    const version = ++generation
    const current = () => !stopped && version === generation
    try {
      const state = await readPanel(transport, room)
      if (!current()) return
      if (!state) throw new RadioError('deliberation_state', 'refused', 'not a deliberation')
      panel.value = state
      error.value = null
      const nextSignature = JSON.stringify([state.round, state.outcome, state.expired])
      const reads = await Promise.allSettled([
        (async () => {
          const since = loaded ? messages.value.at(-1)?.seq ?? 0 : undefined
          let page = await readMessages(transport, room, person(), since === undefined ? {} : { since })
          let incoming = page
          for (let pages = 1; pages < 10 && page.length === 500 && current(); pages++) {
            const cursor = page.at(-1)!.seq
            page = await readMessages(transport, room, person(), { since: cursor })
            incoming = incoming.concat(page).slice(-500)
            if (page.length && page.at(-1)!.seq <= cursor) break
          }
          if (!current()) return
          const combined = loaded ? messages.value.concat(incoming) : incoming
          if (!loaded || incoming.length) messages.value = [...new Map(combined.map(message => [message.seq, message])).values()].sort((a, b) => a.seq - b.seq).slice(-500)
          loaded = true
        })(),
        (async () => {
          if (signature === nextSignature) return
          const answer = await readResult(transport, room)
          if (current()) { result.value = answer; signature = nextSignature }
        })(),
        (async () => {
          if (knownTitle || titleAttempts >= 3) return
          titleAttempts++
          const rooms = await readRooms(transport)
          const found = rooms.find(item => item.id === room)
          if (current() && found) { title.value = found.title; created.value = found.created; knownTitle = true }
        })(),
      ])
      if (!current()) return
      const failed = reads.find(answer => answer.status === 'rejected')
      conversationError.value = failed?.status === 'rejected' ? String(failed.reason.message) : null
    } catch (reason) { if (current()) error.value = reason as RadioError }
    finally {
      running = false
      if (current()) {
        loading.value = false
        now.value = Date.now() / 1000
        timer = setTimeout(cycle, rerun ? 0 : 5000)
        rerun = false
      }
    }
  }
  onMounted(cycle)
  onUnmounted(() => { stopped = true; generation++; clearTimeout(timer) })
  return { panel, messages, result, title, created, loading, error, conversationError, now, groups, cycle }
}
