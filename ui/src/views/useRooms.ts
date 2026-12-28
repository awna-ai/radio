import { computed, onMounted, onUnmounted, ref } from 'vue'
import { readRooms, readMessages, readStatus, readPanel, type Room, type Message, type StatusLine, type PanelState } from '../rooms'
import { RadioError, type RadioTransport } from '../transport'
import { createSeen, localSeenStore } from '../seen'
import { describeMessage } from '../people'

export interface ListedRoom extends Room {
  preview: string
  when: number
  unread: number
  panel: PanelState | null | undefined
}
interface Detail { preview?: Message; previewSeq?: number; panel?: PanelState | null; panelSeq?: number }

export function useRooms(transport: RadioTransport, person: () => string) {
  const rooms = ref<Room[]>([])
  const drafts = ref(new Map<string, string>())
  const details = ref(new Map<string, Detail>())
  const loading = ref(true)
  const error = ref<RadioError | null>(null)
  const selected = ref<string | null>(null)
  const messages = ref<Message[]>([])
  const status = ref<StatusLine[]>([])
  const conversationError = ref<string | null>(null)
  const now = ref(Date.now() / 1000)
  const seen = createSeen(localSeenStore())
  const seenVersion = ref(0)
  let generation = 0
  let stopped = false
  let timer: ReturnType<typeof setTimeout> | undefined
  let started = 0
  let running = false
  let rerun = false
  let pendingOpen: string | null = null
  let pendingFrom = 0
  let loaded = false
  let conversationChain = Promise.resolve()

  const listed = computed<ListedRoom[]>(() => {
    seenVersion.value
    return rooms.value.map(room => {
      const detail = details.value.get(room.id)
      const panel = detail?.panel
      const live = panel?.outcome === 'open' && !panel.expired
      const preview = live
        ? `Round ${panel.round + 1} · ${panel.posted.length} of ${panel.seats.length} ${panel.posted.length === 1 ? 'has' : 'have'} posted`
        : detail?.preview ? describeMessage(detail.preview, person()) : 'No messages yet'
      return { ...room, preview, when: detail?.preview?.sentAt ?? room.created, unread: seen.unread(room), panel }
    }).sort((a, b) => b.when - a.when || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0))
  })
  const openRoom = computed(() => listed.value.find(room => room.id === selected.value) ?? null)

  function refresh(): Promise<void> {
    const room = selected.value
    const version = generation
    const current = () => !stopped && version === generation
    conversationChain = conversationChain.then(async () => {
      if (room === null || !current()) return
      const since = loaded ? messages.value.at(-1)?.seq ?? 0 : undefined
      const results = await Promise.allSettled([
        (async () => {
          let page = await readMessages(transport, room, person(), since === undefined ? {} : { since })
          let incoming = page
          for (let pages = 1; pages < 10 && page.length === 500 && current(); pages++) {
            const cursor = page.at(-1)!.seq
            page = await readMessages(transport, room, person(), { since: cursor })
            incoming = incoming.concat(page).slice(-500)
            if (page.length && page.at(-1)!.seq <= cursor) break
          }
          if (!current()) return
          const combined = since === undefined ? incoming : messages.value.concat(incoming)
          messages.value = [...new Map(combined.map(message => [message.seq, message])).values()]
            .sort((a, b) => a.seq - b.seq).slice(-500)
          loaded = true
          seen.mark(room, messages.value.at(-1)?.seq ?? 0)
          seenVersion.value++
        })(),
        readStatus(transport, room).then(lines => { if (current()) status.value = lines }),
      ])
      if (!current()) return
      const failed = results.find(result => result.status === 'rejected')
      conversationError.value = failed?.status === 'rejected' ? String(failed.reason.message) : null
    })
    return conversationChain
  }
  function sent(room: string, body: string): void {
    if (drafts.value.get(room) === body) drafts.value.delete(room)
    if (room === selected.value) void refresh()
  }
  function select(room: string): Promise<void> {
    if (room === selected.value) return Promise.resolve()
    generation++
    selected.value = room
    messages.value = []
    status.value = []
    loaded = false
    conversationError.value = null
    conversationChain = Promise.resolve()
    return refresh()
  }

  async function readDetails(list: Room[]): Promise<void> {
    const tasks: (() => Promise<void>)[] = []
    for (const room of list) {
      const detail = details.value.get(room.id) ?? {}
      details.value.set(room.id, detail)
      if (detail.panel !== null && (detail.panel === undefined || detail.panel.outcome === 'open' || detail.panelSeq !== room.lastSeq)) {
        tasks.push(async () => {
          const panel = await readPanel(transport, room.id)
          if (!stopped) Object.assign(details.value.get(room.id)!, { panel, panelSeq: room.lastSeq })
        })
      }
      if (room.lastSeq > 0 && detail.previewSeq !== room.lastSeq) {
        tasks.push(async () => {
          const page = await readMessages(transport, room.id, person(), { limit: 1 })
          if (!stopped) Object.assign(details.value.get(room.id)!, { preview: page.at(-1), previewSeq: room.lastSeq })
        })
      }
    }
    let index = 0
    await Promise.all(Array.from({ length: Math.min(4, tasks.length) }, async () => {
      while (index < tasks.length && !stopped) {
        const task = tasks[index++]!
        try { await task() } catch { /* Retry unknown kinds and missing previews on the next poll. */ }
      }
    }))
  }
  function opened(room: string): void {
    if (stopped) return
    pendingOpen = room
    pendingFrom = started + 1
    if (running) rerun = true
    else {
      clearTimeout(timer)
      void cycle()
    }
  }
  async function cycle(): Promise<void> {
    const number = ++started
    running = true
    try {
      const list = await readRooms(transport)
      if (stopped) return
      rooms.value = list
      loading.value = false
      error.value = null
      seen.update(list)
      seenVersion.value++
      const ids = new Set(list.map(room => room.id))
      for (const id of details.value.keys()) if (!ids.has(id)) details.value.delete(id)
      await readDetails(list)
      if (stopped) return
      if (pendingOpen !== null && number >= pendingFrom && ids.has(pendingOpen)) {
        const room = pendingOpen
        pendingOpen = null
        await select(room)
      } else {
        if (pendingOpen !== null && number >= pendingFrom) pendingOpen = null
        if (!selected.value || !ids.has(selected.value)) {
          if (listed.value.length) await select(listed.value[0]!.id)
          else {
            generation++
            selected.value = null
            messages.value = []
            status.value = []
          }
        } else await refresh()
      }
    } catch (reason) {
      if (!stopped) error.value = reason as RadioError
    } finally {
      running = false
      if (!stopped) {
        loading.value = false
        now.value = Date.now() / 1000
        timer = setTimeout(cycle, rerun ? 0 : 5000)
        rerun = false
      }
    }
  }
  onMounted(cycle)
  onUnmounted(() => { stopped = true; generation++; clearTimeout(timer) })
  return { drafts, listed, openRoom, messages, status, loading, error, conversationError, now, select, sent, opened }
}
