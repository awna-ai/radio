import { local, readNetworks, type Network } from './networks'
import { readParticipant, readQuote, type Participant, type Quote } from './quotes'
import { callRadio, RadioError, unreadableMessage, type RadioTransport } from './transport'

export interface Room { id: string; home: string; title: string; created: number; lastSeq: number; network: string; scope: string; /** The linked network it is shared with. */ sharedWith?: string }
/** Which room, among the rooms of every network. */
export interface RoomAt { id: string; network: string }
export interface Member { kind: string; name: string }
export interface Message { seq: number; kind: string; authorHost: string; author: Member; body: string; sentAt: number; quote?: Quote
  /** Whose computer wrote it, as the room's home says. Only in a room of an internal or external network. */
  participant?: Participant
  /** A moderator hid it: the author and the body are Radio's own words. */
  hidden?: true
  /** A sentence of Radio's to show with it. */
  note?: string }
export interface StatusLine { key: string; line: string; setBy: Member; setAt: number; participant?: Participant }
/** What a member of this computer wrote for a room another computer keeps, until that computer has it. */
export interface OutboxEntry { id: string; kind: string; author: Member; /** A status edit's line, or its key when it clears one. */ body: string; /** The status key of a status edit. */ key?: string; sentAt: number; state: 'waiting' | 'delivered' | 'unreachable' }
export interface PanelState { kind: string; round: number; seats: Member[]; posted: Member[]; outcome: string; expired: boolean; n?: number; timeBox?: string; timeBoxEnds?: number; turns: { round: number; seqs: number[] }[] }

function object(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
}
function integer(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 0
}
function safeInteger(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0
}
function finite(value: unknown): value is number { return typeof value === 'number' && Number.isFinite(value) }
function unreadable(op: string): never { throw new RadioError(op, 'unreadable', unreadableMessage) }
function member(value: unknown, op: string): Member {
  if (!object(value) || typeof value.kind !== 'string' || typeof value.name !== 'string') return unreadable(op)
  return { kind: value.kind, name: value.name }
}
/** Whose computer a message or a line came from. One that doesn't read is no answer, or it would show without its warning. */
function participant(value: unknown, op: string): { participant?: Participant } {
  if (value === undefined) return {}
  const read = readParticipant(value)
  return read === null ? unreadable(op) : { participant: read }
}

/** One room's key among the rooms of every network, since an id can pass to another network's room. */
export function roomKey(room: RoomAt): string { return room.network === local ? room.id : `${room.network}/${room.id}` }

/** An op on one room. For a network's room it opts in, and takes the answer only when it is that network's: another network's room can hold the id by now. */
export async function callRoom(transport: RadioTransport, op: string, request: { room: string } & Record<string, unknown>, network: string): Promise<Record<string, unknown>> {
  if (network === local) return callRadio(transport, op, request)
  const answer = await callRadio(transport, op, { ...request, networks: true })
  if (answer.room_network !== network) throw new RadioError(op, 'refused', 'the room is in another network')
  return answer
}

export interface ListedRooms {
  rooms: Room[]
  /** Null when Radio didn't list them. */
  networks: Network[] | null
  /** Why the networks' rooms are missing, or null when they are here. */
  failed: string | null
  /** A network has more rooms than this list takes, so some are left out. */
  more: boolean
}
/** Pages of one walk over every network's rooms, which come by id with the networks mixed. */
const networkPages = 40
/** Rooms kept of each network, so one that opens very many takes no other's place. */
const roomsEach = 500
/** This computer's own rooms, asked for apart so that no network can crowd them out, then every network's. */
export async function readListed(transport: RadioTransport): Promise<ListedRooms> {
  const [own, others, networks] = await Promise.allSettled([readRooms(transport), readNetworkRooms(transport), readNetworks(transport)])
  if (own.status === 'rejected') throw own.reason
  const there = others.status === 'fulfilled' ? others.value : { rooms: [], more: false }
  return {
    rooms: [...own.value, ...there.rooms],
    networks: networks.status === 'fulfilled' ? networks.value : null,
    failed: others.status === 'rejected' ? (others.reason as RadioError).message : null,
    more: there.more,
  }
}
async function readNetworkRooms(transport: RadioTransport): Promise<{ rooms: Room[]; more: boolean }> {
  const rooms: Room[] = []
  const counts = new Map<string, number>()
  const { more } = await walkRooms(transport, true, networkPages, page => {
    for (const room of page) {
      if (room.network === local) continue
      const count = (counts.get(room.network) ?? 0) + 1
      counts.set(room.network, count)
      if (count <= roomsEach) rooms.push(room)
    }
  })
  return { rooms, more: more || [...counts.values()].some(count => count > roomsEach) }
}

export async function readRooms(transport: RadioTransport): Promise<Room[]> {
  const rooms: Room[] = []
  await walkRooms(transport, false, 10, page => { rooms.push(...page) })
  return rooms
}
/** Hands each page of rooms to `take` until it answers true, and says whether there were more pages than it may read. */
async function walkRooms(transport: RadioTransport, networks: boolean, pages: number, take: (page: Room[]) => boolean | void): Promise<{ more: boolean }> {
  let after: string | undefined
  for (let page = 0; page < pages; page++) {
    const answer = await callRadio(transport, 'list_rooms', { limit: 500, ...(after === undefined ? {} : { after }), ...(networks ? { networks } : {}) })
    if (!Array.isArray(answer.rooms)) return unreadable('list_rooms')
    const rooms = answer.rooms.slice(0, 500).map((room): Room => {
      if (!object(room) || typeof room.id !== 'string' || typeof room.home !== 'string' || typeof room.title !== 'string'
        || !finite(room.created) || !integer(room.last_seq)
        || (networks && (typeof room.network !== 'string' || typeof room.scope !== 'string'))
        || (room.shared_with !== undefined && typeof room.shared_with !== 'string')) return unreadable('list_rooms')
      return { id: room.id, home: room.home, title: room.title, created: room.created, lastSeq: room.last_seq,
        network: networks ? room.network as string : local, scope: networks ? room.scope as string : local,
        ...(room.shared_with === undefined ? {} : { sharedWith: room.shared_with }) }
    })
    if (take(rooms)) return { more: false }
    if (answer.rooms.length !== 500) return { more: false }
    after = rooms[rooms.length - 1]!.id
  }
  return { more: true }
}
/** One room as the list has it, wherever the list has it. */
export async function findRoom(transport: RadioTransport, id: string, network: string): Promise<Room | undefined> {
  let found: Room | undefined
  await walkRooms(transport, network !== local, network === local ? 10 : networkPages, page => {
    found = page.find(room => room.id === id && room.network === network)
    return found !== undefined
  })
  return found
}

export interface RoomRead {
  messages: Message[]
  /** A sentence of Radio's to show with the room. */
  note: string | null
  /** Where a network's room is by now, since the person can mark its network anew. */
  place?: Pick<Room, 'network' | 'scope' | 'sharedWith'>
  /** Oldest first. Empty in a room this computer keeps. */
  outbox: OutboxEntry[]
}
function readOutbox(value: unknown): OutboxEntry[] {
  if (value === undefined) return []
  if (!Array.isArray(value)) return unreadable('read')
  return value.map((entry): OutboxEntry => {
    if (!object(entry) || typeof entry.post_id !== 'string' || (entry.kind !== undefined && typeof entry.kind !== 'string') || typeof entry.body !== 'string' || !finite(entry.sent_at)
      || (entry.key !== undefined && typeof entry.key !== 'string') || typeof entry.unreachable !== 'boolean' || (entry.seq !== undefined && entry.seq !== null && !integer(entry.seq))) return unreadable('read')
    return { id: entry.post_id, kind: entry.kind ?? 'post', author: member(entry.author, 'read'), body: entry.body, ...(entry.key === undefined ? {} : { key: entry.key }), sentAt: entry.sent_at,
      state: entry.unreachable ? 'unreachable' : integer(entry.seq) ? 'delivered' : 'waiting' }
  })
}
interface ReadOptions { since?: number; limit?: number; network?: string }

/** Reads as the person, who alone gets a quote's parts. */
export async function readRoom(transport: RadioTransport, room: string, person: string, { since, limit, network = local }: ReadOptions = {}): Promise<RoomRead> {
  const request = { room, ...(since === undefined ? {} : { since }), ...(limit === undefined ? {} : { limit }) }
  const { messages, note, outbox, room_scope: scope, room_shared_with: sharedWith } = await callRoom(transport, 'read', { ...request, reader: { kind: 'human', name: person } }, network).catch((error: unknown) => {
    // An older Radio and a shared computer take no reader. Without one a quote is only its sentence, so the room still reads.
    if (error instanceof RadioError && error.kind === 'refused') return callRoom(transport, 'read', request, network)
    throw error
  })
  if (!Array.isArray(messages) || (note !== undefined && typeof note !== 'string')) return unreadable('read')
  const place = network === local ? {} : { place: { network, scope: typeof scope === 'string' ? scope : 'unknown', ...(typeof sharedWith === 'string' ? { sharedWith } : {}) } }
  return { note: note ?? null, ...place, outbox: readOutbox(outbox), messages: messages.slice(-(limit ?? (since === undefined ? 50 : 500))).map((message): Message => {
    if (!object(message) || !integer(message.seq) || typeof message.kind !== 'string' || typeof message.author_host !== 'string'
      || typeof message.body !== 'string' || !finite(message.sent_at)
      || (message.hidden !== undefined && typeof message.hidden !== 'boolean') || (message.note !== undefined && typeof message.note !== 'string')) return unreadable('read')
    // One this screen can't read shows as its sentence, so it never keeps the rest of the room from the person.
    const quote = readQuote(message.quote)
    return { seq: message.seq, kind: message.kind, authorHost: message.author_host, author: member(message.author, 'read'), body: message.body, sentAt: message.sent_at,
      ...(quote === null ? {} : { quote }), ...participant(message.participant, 'read'),
      ...(message.hidden ? { hidden: true as const } : {}), ...(message.note === undefined ? {} : { note: message.note }) }
  }) }
}
export async function readMessages(transport: RadioTransport, room: string, person: string, options: ReadOptions = {}): Promise<Message[]> {
  return (await readRoom(transport, room, person, options)).messages
}

export async function readStatus(transport: RadioTransport, room: string, network = local): Promise<StatusLine[]> {
  const { status } = await callRoom(transport, 'status', { room }, network)
  if (!Array.isArray(status)) return unreadable('status')
  return status.map((line): StatusLine => {
    if (!object(line) || typeof line.key !== 'string' || typeof line.line !== 'string' || !finite(line.set_at)) return unreadable('status')
    return { key: line.key, line: line.line, setBy: member(line.set_by, 'status'), setAt: line.set_at, ...participant(line.participant, 'status') }
  })
}

export async function readPanel(transport: RadioTransport, room: string, network = local): Promise<PanelState | null> {
  let answer: Record<string, unknown>
  try { answer = await callRoom(transport, 'deliberation_state', { room }, network) }
  catch (error) {
    if (error instanceof RadioError && error.kind === 'refused' && error.message === 'not a deliberation') return null
    throw error
  }
  const panel = answer.deliberation
  if (!object(panel) || typeof panel.kind !== 'string' || !safeInteger(panel.round) || !Array.isArray(panel.seats)
    || !Array.isArray(panel.posted) || typeof panel.outcome !== 'string'
    || (panel.n !== undefined && (!integer(panel.n) || panel.n === 0))
    || (panel.time_box !== undefined && typeof panel.time_box !== 'string')
    || (panel.time_box_ends !== undefined && !finite(panel.time_box_ends))
    || (panel.turns !== undefined && (!Array.isArray(panel.turns) || panel.turns.length > 50 || !panel.turns.every(value => object(value) && safeInteger(value.round) && value.round >= 1 && Array.isArray(value.seqs) && value.seqs.length <= 24 && value.seqs.every(safeInteger))))
    || (panel.expired !== undefined && typeof panel.expired !== 'boolean')) return unreadable('deliberation_state')
  return { kind: panel.kind, round: panel.round, seats: panel.seats.map(value => member(value, 'deliberation_state')),
    posted: panel.posted.map(value => member(value, 'deliberation_state')), outcome: panel.outcome, expired: panel.expired ?? false, turns: (panel.turns ?? []) as PanelState['turns'],
    ...(panel.time_box_ends === undefined ? {} : { timeBoxEnds: panel.time_box_ends as number }),
    ...(panel.n === undefined ? {} : { n: panel.n as number }), ...(panel.time_box === undefined ? {} : { timeBox: panel.time_box as string }) }
}

/** Posts as the person. For a network's room it names the network the person chose, so that no other network's room of the same id takes the post. */
export async function postAsPerson(transport: RadioTransport, { id, network }: RoomAt, person: string, body: string): Promise<'posted' | 'asked'> {
  const answer = await callRadio(transport, 'post', { room: id, author: { kind: 'human', name: person }, body, ...(network === local ? {} : { networks: true, network }) })
  if (answer.confirming === true) return 'asked'
  return integer(answer.seq) || (answer.queued === true && typeof answer.post_id === 'string') ? 'posted' : unreadable('post')
}

export async function createRoom(transport: RadioTransport, { id, network }: RoomAt, title: string): Promise<'opened' | 'asked'> {
  const answer = await callRadio(transport, 'create_room', { room: id, title, ...(network === local ? {} : { network }) })
  return answer.confirming === true ? 'asked' : 'opened'
}
