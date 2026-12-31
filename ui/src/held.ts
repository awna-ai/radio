import type { Network } from './networks'
import { local, networkLabel } from './networks'
import { roomKey, type Member, type RoomAt } from './rooms'
import { callRadio, RadioError, unreadableMessage, type RadioTransport } from './transport'

/** Something a member wrote that Radio keeps until the person approves or declines it. */
export interface HeldWrite {
  id: string
  /** For a `room` or a `convene`, the room it would open. */
  room: string
  network: string
  /** The linked network the room is, or would be, shared with. */
  sharedWith?: string
  /** `post`, `status`, `turn`, `room` or `convene`. */
  kind: string
  author: Member
  /** The exact text: a status line's line, a room's title, a deliberation's question. */
  body: string
  key?: string
  expiresAt?: number
  /** The network its app says it was drafted from, or `local`. */
  draftedFrom?: string
  /** What the app's own leak check said: `passed`, `flagged` or `not_run`. */
  leakCheck: string
  heldAt: number
  convene?: { kind: string; n?: number; seats: Member[]; timeBox?: string }
}
export type LeakCheck = 'passed' | 'flagged'
/** A member of the host's app that is bound to one network, so it may write there. */
export interface BoundMember extends Member { network: string }
/** Where a reviewed text goes, as the host app's leak check gets it. */
export interface LeakCheckPlace extends RoomAt { sharedWith?: string; draftedFrom?: string }
/** A room in an external network that the host's app opened, or asked to open, from a room of the person's. */
export interface OutsideConversation { from: RoomAt; to: RoomAt }

function object(value: unknown): value is Record<string, unknown> { return value !== null && typeof value === 'object' && !Array.isArray(value) }
function finite(value: unknown): value is number { return typeof value === 'number' && Number.isFinite(value) }
function text(value: unknown): value is string | undefined { return value === undefined || typeof value === 'string' }
function unreadable(op: string): never { throw new RadioError(op, 'unreadable', unreadableMessage) }

export async function readHeld(transport: RadioTransport): Promise<HeldWrite[]> {
  const op = 'outbox_list'
  const { held_posts: held } = await callRadio(transport, 'outbox_list')
  if (!Array.isArray(held)) return unreadable(op)
  const member = (value: unknown): Member => object(value) && typeof value.kind === 'string' && typeof value.name === 'string' ? { kind: value.kind, name: value.name } : unreadable(op)
  return held.map((entry): HeldWrite => {
    if (!object(entry) || typeof entry.id !== 'string' || typeof entry.room !== 'string' || typeof entry.network !== 'string' || typeof entry.kind !== 'string'
      || typeof entry.body !== 'string' || typeof entry.leak_check !== 'string' || !finite(entry.held_at) || !text(entry.shared_with) || !text(entry.key) || !text(entry.drafted_from)
      || (entry.expires_at !== undefined && !finite(entry.expires_at))) return unreadable(op)
    const { convene } = entry
    if (convene !== undefined && (!object(convene) || typeof convene.kind !== 'string' || !Array.isArray(convene.seats) || (convene.n !== undefined && !finite(convene.n)) || !text(convene.time_box))) return unreadable(op)
    return { id: entry.id, room: entry.room, network: entry.network, kind: entry.kind, author: member(entry.author), body: entry.body, leakCheck: entry.leak_check, heldAt: entry.held_at,
      ...(entry.shared_with === undefined ? {} : { sharedWith: entry.shared_with }), ...(entry.key === undefined ? {} : { key: entry.key }),
      ...(entry.expires_at === undefined ? {} : { expiresAt: entry.expires_at }), ...(entry.drafted_from === undefined ? {} : { draftedFrom: entry.drafted_from }),
      ...(convene === undefined ? {} : { convene: { kind: convene.kind as string, seats: (convene.seats as unknown[]).map(member),
        ...(convene.n === undefined ? {} : { n: convene.n as number }), ...(convene.time_box === undefined ? {} : { timeBox: convene.time_box as string }) } }) }
  })
}

/** Asks to send a held write. It changes nothing: Radio asks the person in its own alert, and only a yes there sends it. */
export async function askApprove(transport: RadioTransport, id: string, { edited, as }: { edited?: { body: string; leakCheck: LeakCheck }; as?: Member }): Promise<void> {
  const answer = await callRadio(transport, 'outbox_approve', { id, ...(as === undefined ? {} : { as: { kind: as.kind, name: as.name } }), ...(edited === undefined ? {} : { body: edited.body, leak_check: edited.leakCheck }) })
  if (answer.confirming !== true) unreadable('outbox_approve')
}
/** Asks to drop a held write, in the same alert. */
export async function askDecline(transport: RadioTransport, id: string): Promise<void> {
  const answer = await callRadio(transport, 'outbox_decline', { id })
  if (answer.confirming !== true) unreadable('outbox_decline')
}

/** Whether approving it opens a room, so that its text is a title and this computer the one that opens it. */
export function opensRoom(held: HeldWrite): boolean { return held.kind === 'room' || held.kind === 'convene' }
export function heldKind(held: HeldWrite, deliberation: string): string {
  const kinds: Record<string, string> = { post: 'Post', status: 'Status line', turn: 'Turn', room: 'New room', convene: `New ${deliberation.toLowerCase()}` }
  return Object.hasOwn(kinds, held.kind) ? kinds[held.kind]! : held.kind
}
/** What to call where it goes: the room's title, or the title it would open one under. */
export function heldTitle(held: HeldWrite, rooms: { key: string; title: string }[]): string {
  return opensRoom(held) ? held.body : rooms.find(room => room.key === heldKey(held))?.title ?? held.room
}
/** `roomKey` of the room it goes into, or would open. */
export function heldKey(held: HeldWrite): string { return roomKey({ id: held.room, network: held.network }) }
/** A network by what the screen calls it, this computer's own rooms too. */
export function originLabel(network: string, networks: Network[]): string { return network === local ? 'This computer' : networkLabel(network, networks) }

/** Why Radio couldn't take this as the new text, or null. It would cut a title short without a word, and refuse the rest only after the person said yes. */
export function tooLong(held: HeldWrite, body: string): string | null {
  if (opensRoom(held)) return [...body].length > 120 ? 'A title can be at most 120 characters.' : null
  if (held.kind === 'status') return [...body].length > 200 ? 'A status line can be at most 200 characters.' : null
  return new TextEncoder().encode(body).length > 4096 ? 'A message can be at most 4 KB.' : null
}
