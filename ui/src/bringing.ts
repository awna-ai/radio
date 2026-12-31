import { apart, groupRooms, local, networkLabel, roomScope, shared, type Network } from './networks'
import { statusChange } from './people'
import { inQuotes } from './quotes'
import type { Message, Room, RoomAt } from './rooms'
import { callRadio, RadioError, unreadableMessage, type RadioTransport } from './transport'

/** What of a room is brought in: posts by their numbers, or what its deliberation came to. */
export type Picked = { messages: number[] } | { result: true }
/** A room a quote may go into, with what the list calls it. */
export interface Target extends Room { label: string }
/** Radio takes no more messages than this in one quote. */
export const mostMessages = 50
/** Radio takes no longer note, in characters. */
export const longestNote = 200
/** Most of a title that the list shows, so that a long one can't push its network out of view. */
const longestTitle = 40
function cut(title: string): string {
  const letters = [...title]
  return letters.length > longestTitle ? `${letters.slice(0, longestTitle - 1).join('')}…` : title
}

/** Whether Radio lets the person bring what a room holds into another. Their own rooms hold their own words. */
export function quotable(room: Pick<Room, 'scope'>): boolean { return shared(room.scope) }
/** Whether a message can be quoted: a post, and none a moderator hid or may have, as a note of Radio's says. */
export function canPick(message: Message): boolean { return message.kind === 'post' && !message.hidden && message.note === undefined }

/** The rooms a quote from this one may go into, the most trusted first: the person's own, and an internal network's only for what is external alone. */
export function targets(from: RoomAt & Pick<Room, 'scope' | 'sharedWith'>, rooms: Room[], networks: Network[]): Target[] {
  // Radio may go by another mark for a network this computer is no longer in, and lists none.
  const joined = networks.filter(network => network.state === 'member')
  const scopeOf = (id: string) => joined.find(network => network.id === id)?.scope
  const outside = from.scope === 'external' && (from.sharedWith === undefined || scopeOf(from.sharedWith) === 'external')
  const open = rooms.filter(room => {
    if (room.network === local) return true
    if (scopeOf(room.network) === undefined) return false
    const scope = roomScope(room, joined)
    return scope === 'personal' || (scope === 'internal' && outside)
  })
  return groupRooms(open, networks).flatMap(group => [...group.rooms].sort((a, b) => a.title.localeCompare(b.title) || (a.id < b.id ? -1 : 1)).map(room => {
    const twin = group.rooms.some(other => other.id !== room.id && cut(other.title) === cut(room.title))
    const place = room.network === local ? 'This computer' : `${apart(networkLabel(room.network, networks))} (${room.scope})`
    return { ...room, label: `${apart(inQuotes(cut(room.title)))} · ${place}${twin ? ` · ${room.id}` : ''}` }
  }))
}

/** How many messages between the first and the last picked are not in the quote, as Radio counts them: every number but a status change's. */
export function leftOut(picked: Message[], messages: Message[]): number {
  const [first, last] = [picked[0]?.seq, picked.at(-1)?.seq]
  if (first === undefined || last === undefined) return 0
  const changes = messages.filter(({ seq, kind }) => seq > first && seq < last && statusChange(kind)).length
  return last - first + 1 - picked.length - changes
}

/** Asks Radio to copy what was picked into another room, as the person. It says which networks both rooms are in, so no other network's room of the same id is read or written. */
export async function bringIn(transport: RadioTransport, from: RoomAt, picked: Picked, into: RoomAt, person: string, { note, assistantsMayRead }: { note: string; assistantsMayRead: boolean }): Promise<'posted' | 'queued' | 'asked'> {
  const answer = await callRadio(transport, 'quote_post', {
    from: from.id, from_network: from.network, ...('result' in picked ? picked : { messages: [...picked.messages].sort((a, b) => a - b) }),
    room: into.id, ...(into.network === local ? {} : { network: into.network }), author: { kind: 'human', name: person },
    ...(note.trim() ? { note: note.trim() } : {}), ...(assistantsMayRead ? { assistants_may_read: true } : {}),
  })
  if (answer.confirming === true) return 'asked'
  if (answer.queued === true && typeof answer.post_id === 'string') return 'queued'
  if (Number.isInteger(answer.seq)) return 'posted'
  throw new RadioError('quote_post', 'unreadable', unreadableMessage)
}
