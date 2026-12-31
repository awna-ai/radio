import { shared } from '../networks'
import { readRoom, type Message, type RoomRead } from '../rooms'
import type { RadioTransport } from '../transport'

/** How many of the newest messages a room others write in reads again each time, since a moderator can hide one or bring it back. */
const again = 50

/** The room's messages with what came since `held` (null before the first read), or null once `current` says nobody waits for them. */
export async function readOn(transport: RadioTransport, room: { id: string; network: string; scope: string }, person: string, held: Message[] | null, current: () => boolean): Promise<RoomRead | null> {
  const from = held === null ? undefined : shared(room.scope) ? Math.max(0, ((held.at(-again) ?? held[0])?.seq ?? 0) - 1) : held.at(-1)?.seq ?? 0
  const read = (since: number | undefined) => readRoom(transport, room.id, person, { network: room.network, ...(since === undefined ? {} : { since }) })
  let page = await read(from)
  let incoming = page.messages
  for (let pages = 1; pages < 10 && page.messages.length === 500 && current(); pages++) {
    const cursor = page.messages.at(-1)!.seq
    page = await read(cursor)
    incoming = incoming.concat(page.messages).slice(-500)
    if (page.messages.length && page.messages.at(-1)!.seq <= cursor) break
  }
  if (!current()) return null
  // The last page's: a post the first page still had as waiting can be one of the messages by then.
  const { messages: _, ...about } = page
  const kept = from === undefined ? [] : held!.filter(message => message.seq <= from)
  if (held !== null && !incoming.length && kept.length === held.length) return { ...about, messages: held }
  return { ...about, messages: [...new Map(kept.concat(incoming).map(message => [message.seq, message])).values()].sort((a, b) => a.seq - b.seq).slice(-500) }
}
