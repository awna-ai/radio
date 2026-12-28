import { readQuote, type Quote } from './quotes'
import { callRadio, RadioError, unreadableMessage, type RadioTransport } from './transport'

export interface Room { id: string; home: string; title: string; created: number; lastSeq: number }
export interface Member { kind: string; name: string }
export interface Message { seq: number; kind: string; authorHost: string; author: Member; body: string; sentAt: number; quote?: Quote }
export interface StatusLine { key: string; line: string; setBy: Member; setAt: number }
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

export async function readRooms(transport: RadioTransport): Promise<Room[]> {
  const rooms: Room[] = []
  let after: string | undefined
  for (let page = 0; page < 10; page++) {
    const answer = await callRadio(transport, 'list_rooms', { limit: 500, ...(after === undefined ? {} : { after }) })
    if (!Array.isArray(answer.rooms)) return unreadable('list_rooms')
    for (const room of answer.rooms.slice(0, 500)) {
      if (!object(room) || typeof room.id !== 'string' || typeof room.home !== 'string' || typeof room.title !== 'string'
        || !finite(room.created) || !integer(room.last_seq)) return unreadable('list_rooms')
      rooms.push({ id: room.id, home: room.home, title: room.title, created: room.created, lastSeq: room.last_seq })
    }
    if (answer.rooms.length !== 500) break
    after = rooms[rooms.length - 1]!.id
  }
  return rooms
}

/** Reads as the person, who alone gets a quote's parts. */
export async function readMessages(transport: RadioTransport, room: string, person: string, options: { since?: number; limit?: number } = {}): Promise<Message[]> {
  const request: Record<string, unknown> = { room }
  if (options.since !== undefined) request.since = options.since
  if (options.limit !== undefined) request.limit = options.limit
  const { messages } = await callRadio(transport, 'read', { ...request, reader: { kind: 'human', name: person } }).catch((error: unknown) => {
    // An older Radio and a shared computer take no reader. Without one a quote is only its sentence, so the room still reads.
    if (error instanceof RadioError && error.kind === 'refused') return callRadio(transport, 'read', request)
    throw error
  })
  if (!Array.isArray(messages)) return unreadable('read')
  const limit = options.limit ?? (options.since === undefined ? 50 : 500)
  return messages.slice(-limit).map((message): Message => {
    if (!object(message) || !integer(message.seq) || typeof message.kind !== 'string' || typeof message.author_host !== 'string'
      || typeof message.body !== 'string' || !finite(message.sent_at)) return unreadable('read')
    // One this screen can't read shows as its sentence, so it never keeps the rest of the room from the person.
    const quote = readQuote(message.quote)
    return { seq: message.seq, kind: message.kind, authorHost: message.author_host, author: member(message.author, 'read'), body: message.body, sentAt: message.sent_at,
      ...(quote === null ? {} : { quote }) }
  })
}

export async function readStatus(transport: RadioTransport, room: string): Promise<StatusLine[]> {
  const { status } = await callRadio(transport, 'status', { room })
  if (!Array.isArray(status)) return unreadable('status')
  return status.map((line): StatusLine => {
    if (!object(line) || typeof line.key !== 'string' || typeof line.line !== 'string' || !finite(line.set_at)) return unreadable('status')
    return { key: line.key, line: line.line, setBy: member(line.set_by, 'status'), setAt: line.set_at }
  })
}

export async function readPanel(transport: RadioTransport, room: string): Promise<PanelState | null> {
  let answer: Record<string, unknown>
  try { answer = await callRadio(transport, 'deliberation_state', { room }) }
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

export async function postAsPerson(transport: RadioTransport, room: string, person: string, body: string): Promise<void> {
  const answer = await callRadio(transport, 'post', { room, author: { kind: 'human', name: person }, body })
  if (!integer(answer.seq)) unreadable('post')
}

export async function createRoom(transport: RadioTransport, room: string, title: string): Promise<void> {
  await callRadio(transport, 'create_room', { room, title })
}
