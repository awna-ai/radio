import { computed, onMounted, onUnmounted, reactive, ref } from 'vue'
import { groupRooms, local, shared, type Network } from '../networks'
import { cameOf, type Asked, type Posting, type Sent } from '../posting'
import { readListed, readMessages, readStatus, readPanel, roomKey, type Room, type Message, type OutboxEntry, type StatusLine, type PanelState } from '../rooms'
import { RadioError, type RadioTransport } from '../transport'
import { createSeen, localSeenStore } from '../seen'
import { describeMessage } from '../people'
import { readOn } from './conversation'
import { useOwn } from './useOwn'

/** Reads a poll makes for the rooms' details, so a network that opens room after room can't keep the screen busy. */
export const tasksEach = 400
/** Polls between two reads of the newest message of a room others write in, which a moderator can hide: once a minute. */
const previewsEach = 12

export interface ListedRoom extends Room {
  /** `roomKey` of it. */
  key: string
  preview: string
  when: number
  unread: number
  panel: PanelState | null | undefined
}
interface Detail { preview?: Message; previewSeq?: number; /** The poll that read it. */ previewAt?: number; panel?: PanelState | null; panelSeq?: number }

/** This computer's own rooms, then those asked about longest ago, so each of very many comes round. Of equals the list's order stands: the most trusted network first. */
export function inTurn(rooms: Room[], asked: Map<string, number>): Room[] {
  const last = (room: Room) => room.network === local ? -1 : asked.get(roomKey(room)) ?? 0
  return [...rooms].sort((a, b) => last(a) - last(b))
}

export function useRooms(transport: RadioTransport, person: () => string) {
  const rooms = ref<Room[]>([])
  const networks = ref<Network[]>([])
  /** Why the networks' rooms can't be read, or null when they can. */
  const networksError = ref<string | null>(null)
  /** Whether a network has more rooms than the list takes. */
  const more = ref(false)
  /** The poll that last read a room's details. */
  const asked = new Map<string, number>()
  /** What the person has written for each room, by its key. */
  const drafts = ref(new Map<string, string>())
  /** The post Radio asks the person about in each room, by its key. */
  const asks = ref(new Map<string, Asked>())
  const postings = new Map<string, Posting>()
  /** What is on its way into a room, by its key. */
  function postingIn(room: string): Posting {
    const posting = postings.get(room) ?? reactive<Posting>({ onWay: [], refused: [] })
    postings.set(room, posting)
    return posting
  }
  const { own, learnOwn, retryOwn, here } = useOwn(transport)
  const details = ref(new Map<string, Detail>())
  const loading = ref(true)
  const error = ref<RadioError | null>(null)
  const selected = ref<string | null>(null)
  const messages = ref<Message[]>([])
  const outbox = ref<OutboxEntry[]>([])
  const note = ref<string | null>(null)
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

  const groups = computed(() => {
    seenVersion.value
    return groupRooms(rooms.value.map((room): ListedRoom => {
      const key = roomKey(room)
      const detail = details.value.get(key)
      const panel = detail?.panel
      const live = panel?.outcome === 'open' && !panel.expired
      const preview = live
        ? `Round ${panel.round + 1} · ${panel.posted.length} of ${panel.seats.length} ${panel.posted.length === 1 ? 'has' : 'have'} posted`
        : detail?.preview ? describeMessage(detail.preview, person()) : 'No messages yet'
      return { ...room, key, preview, when: detail?.preview?.sentAt ?? room.created, unread: seen.unread({ id: key, lastSeq: room.lastSeq }), panel }
    }).sort((a, b) => b.when - a.when || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0)), networks.value)
  })
  const listed = computed(() => groups.value.flatMap(group => group.rooms))
  const openRoom = computed(() => listed.value.find(room => room.key === selected.value) ?? null)

  function refresh(): Promise<void> {
    const room = openRoom.value
    const version = generation
    const current = () => !stopped && version === generation
    conversationChain = conversationChain.then(async () => {
      if (room === null || !current()) return
      void retryOwn(room, networks.value)
      const results = await Promise.allSettled([
        readOn(transport, room, person(), loaded ? messages.value : null, current).then(read => {
          if (read === null) return
          messages.value = read.messages
          outbox.value = read.outbox
          const ask = asks.value.get(room.key)
          const came = ask ? cameOf(ask, read, here(room.network, networks.value)) : null
          if (ask && came === 'arrived') written(room.key, ask.body)
          else if (ask && came === 'unreachable') ask.gaveUp = true
          note.value = read.note
          loaded = true
          // Radio leaves some numbers of a network's room out, so the last message's own can be below the room's.
          seen.mark(room.key, Math.max(read.messages.at(-1)?.seq ?? 0, room.network === local ? 0 : room.lastSeq))
          seenVersion.value++
        }),
        readStatus(transport, room.id, room.network).then(lines => { if (current()) status.value = lines }),
      ])
      if (!current()) return
      const failed = results.find(result => result.status === 'rejected')
      conversationError.value = failed?.status === 'rejected' ? String(failed.reason.message) : null
    })
    return conversationChain
  }
  function written(room: string, body: string): void {
    if (asks.value.get(room)?.body === body) asks.value.delete(room)
    if (drafts.value.get(room) === body) drafts.value.delete(room)
  }
  function sent({ room, body, at, outcome }: Sent): void {
    const standing = asks.value.get(room)?.body
    if (outcome === 'posted') written(room, body)
    // What Radio asks about the text in the box stands, though an earlier post is answered after it.
    else if (standing === undefined || standing === body || standing !== drafts.value.get(room)) asks.value.set(room, { body, at })
    if (room === selected.value) void refresh()
  }
  function select(room: string): Promise<void> {
    if (room === selected.value) return Promise.resolve()
    generation++
    selected.value = room
    if (openRoom.value) void learnOwn(openRoom.value, networks.value)
    messages.value = []
    outbox.value = []
    note.value = null
    status.value = []
    loaded = false
    conversationError.value = null
    conversationChain = Promise.resolve()
    return refresh()
  }

  async function readDetails(list: Room[], poll: number): Promise<void> {
    const tasks: (() => Promise<void>)[] = []
    for (const room of inTurn(list, asked)) {
      const key = roomKey(room)
      const detail = details.value.get(key) ?? {}
      details.value.set(key, detail)
      if (detail.panel !== null && (detail.panel === undefined || detail.panel.outcome === 'open' || detail.panelSeq !== room.lastSeq)) {
        tasks.push(async () => {
          asked.set(key, poll)
          const panel = await readPanel(transport, room.id, room.network)
          if (!stopped) Object.assign(details.value.get(key)!, { panel, panelSeq: room.lastSeq })
        })
      }
      if (room.lastSeq > 0 && (detail.previewSeq !== room.lastSeq || (shared(room.scope) && poll - (detail.previewAt ?? 0) >= previewsEach))) {
        tasks.push(async () => {
          asked.set(key, poll)
          const page = await readMessages(transport, room.id, person(), { limit: 1, network: room.network })
          if (!stopped) Object.assign(details.value.get(key)!, { preview: page.at(-1), previewSeq: room.lastSeq, previewAt: poll })
        })
      }
    }
    let index = 0
    const count = Math.min(tasksEach, tasks.length)
    await Promise.all(Array.from({ length: Math.min(4, count) }, async () => {
      while (index < count && !stopped) {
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
      const read = await readListed(transport)
      if (stopped) return
      if (read.networks) networks.value = read.networks
      networksError.value = read.failed
      more.value = read.more
      // The most trusted first, as the list shows them.
      const list = groupRooms(read.failed === null ? read.rooms : [...read.rooms, ...rooms.value.filter(room => room.network !== local)], networks.value).flatMap(group => group.rooms)
      rooms.value = list
      loading.value = false
      error.value = null
      seen.update(list.map(room => ({ id: roomKey(room), lastSeq: room.lastSeq })), read.failed === null && !read.more)
      seenVersion.value++
      const ids = new Set(list.map(roomKey))
      for (const id of details.value.keys()) if (!ids.has(id)) { details.value.delete(id); asked.delete(id) }
      await readDetails(list, number)
      if (stopped) return
      if (pendingOpen !== null && number >= pendingFrom && ids.has(pendingOpen)) {
        const room = pendingOpen
        pendingOpen = null
        await select(room)
      } else {
        if (pendingOpen !== null && number >= pendingFrom) pendingOpen = null
        if (!selected.value || !ids.has(selected.value)) {
          if (listed.value.length) await select(listed.value[0]!.key)
          else {
            generation++
            selected.value = null
            messages.value = []
            outbox.value = []
            note.value = null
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
  return { drafts, asks, postingIn, own, retryOwn, listed, groups, networks, networksError, more, openRoom, messages, outbox, note, status, loading, error, conversationError, now, select, sent, opened }
}
