import type { Participant } from './quotes'
import type { RoomRead } from './rooms'

/** A post Radio asks the person about in its own alert. It is written once they say yes there, and nothing tells an app when they don't. */
export interface Asked { body: string; /** When it was sent, in whole seconds, as Radio's times on this computer may be. */ at: number; /** The person said yes and Radio gave it up since, so Radio no longer asks. It may still arrive. */ gaveUp?: boolean }
/** What came of sending a post. `asked`: nothing is written until the person confirms it. */
export interface Sent { room: string; body: string; at: number; outcome: 'posted' | 'asked' }
/** The posts into one room that Radio hasn't answered, and why it refused those it did since the last Send. The view keeps it, since the box goes away while a read fails or another room is open. */
export interface Posting { onWay: string[]; refused: { body: string; words: string }[] }

/** What tells the person's own post in a room's network. `personal`: every computer in it is the person's. `own`: this one, where Radio says. */
export interface Here { network: string; personal: boolean; own?: Participant }

/** Whether a message somebody wrote as a `person` came from the person's computer. */
function ours(from: Participant | undefined, here: Here): boolean {
  if (from === undefined) return false
  return here.personal ? from.network === here.network : from.fingerprint === here.own?.fingerprint
}

/** The text without what Radio takes out or turns into blanks when it stores one. */
function bare(text: string): string { return text.replace(/[\s\p{C}\p{Default_Ignorable_Code_Point}]+/gu, '') }

/** What came of the post Radio asked about, or null while nothing shows it. `arrived`: it stands in the room, or the computer that keeps the room has it or will be sent it. `unreachable`: Radio gave it up, though it may still arrive. */
export function cameOf(asked: Asked, { messages, outbox }: Pick<RoomRead, 'messages' | 'outbox'>, here: Here): 'arrived' | 'unreachable' | null {
  const body = bare(asked.body)
  const same = (item: { kind: string; sentAt: number; body: string }) => item.kind === 'post' && item.sentAt >= asked.at && bare(item.body) === body
  const sent = outbox.filter(item => item.author.kind === 'human' && same(item))
  // In a copy of a room another computer keeps, the person here is a `person` as everybody else is, so only the computer it came from tells whose post it is.
  if (sent.some(item => item.state !== 'unreachable')
    || messages.some(item => (item.author.kind === 'human' || (item.author.kind === 'person' && ours(item.participant, here))) && same(item))) return 'arrived'
  return sent.length ? 'unreachable' : null
}
