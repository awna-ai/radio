import { computed, onMounted, onUnmounted, ref } from 'vue'
import { local, readNetworks, shared, type Network } from '../networks'
import { findRoom, readPanel, type Message, type OutboxEntry, type PanelState, type Room } from '../rooms'
import { readResult, type PanelResult } from '../results'
import { groupRounds } from '../panels'
import { RadioError, type RadioTransport } from '../transport'
import { readOn } from './conversation'
import { useOwn } from './useOwn'

/** A deliberation's room, with its network, since an id can pass to another network's room. */
export interface PanelRef { id: string; network: string }

export function usePanel(transport: RadioTransport, room: string, person: () => string, network = local) {
  const panel = ref<PanelState | null>(null)
  const messages = ref<Message[]>([])
  const outbox = ref<OutboxEntry[]>([])
  const note = ref<string | null>(null)
  const networks = ref<Network[]>([])
  /** Where the room is. Until Radio says, a network's room counts as one nobody trusts. */
  const place = ref<Pick<Room, 'network' | 'scope' | 'sharedWith'>>({ network, scope: network === local ? local : 'unknown' })
  const result = ref<PanelResult | null>(null)
  const title = ref(room)
  const created = ref<number | null>(null)
  const loading = ref(true)
  const error = ref<RadioError | null>(null)
  const conversationError = ref<string | null>(null)
  const now = ref(Date.now() / 1000)
  const groups = computed(() => panel.value ? groupRounds(messages.value, panel.value) : [])
  const { own, learnOwn, retryOwn, here } = useOwn(transport)
  let learned = false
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
      const state = await readPanel(transport, room, network)
      if (!current()) return
      if (!state) throw new RadioError('deliberation_state', 'refused', 'not a deliberation')
      panel.value = state
      error.value = null
      const nextSignature = JSON.stringify([state.round, state.outcome, state.expired])
      const reads = await Promise.allSettled([
        readOn(transport, { id: room, network, scope: place.value.scope }, person(), loaded ? messages.value : null, current).then(read => {
          if (read === null) return
          messages.value = read.messages
          outbox.value = read.outbox
          note.value = read.note
          if (read.place) place.value = read.place
          loaded = true
        }),
        (async () => {
          // Where others write, a moderator can hide a turn once the result was read, and then Radio gives none.
          if (signature === nextSignature && !shared(place.value.scope)) return
          try {
            const answer = await readResult(transport, room, network)
            if (current()) { result.value = answer; signature = nextSignature }
          } catch (reason) {
            if (current() && shared(place.value.scope) && reason instanceof RadioError && reason.kind === 'refused') { result.value = null; signature = undefined }
            throw reason
          }
        })(),
        (async () => {
          if (knownTitle || titleAttempts >= 3) return
          titleAttempts++
          const found = await findRoom(transport, room, network)
          if (current() && found) { title.value = found.title; created.value = found.created; knownTitle = true }
        })(),
        (async () => {
          if (network === local) return
          const list = await readNetworks(transport)
          if (current()) networks.value = list
        })(),
      ])
      if (!current()) return
      if (learned) retryOwn(place.value, networks.value)
      else if (networks.value.length) { learned = true; void learnOwn(place.value, networks.value) }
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
  return { panel, messages, outbox, own, here, result, title, created, loading, error, conversationError, now, groups, cycle, place, networks, note }
}
