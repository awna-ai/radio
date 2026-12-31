import type { Participant } from './quotes'
import type { RoomRead } from './rooms'

/** A post Radio asks the person about in its own alert. It is written once they say yes there, and nothing tells an app when they don't. */
export interface Asked { body: string; /** When it was sent, in whole seconds, as Radio's times on this computer may be. */ at: number }
/** What came of sending a post. `asked`: nothing is written until the person confirms it. */
export interface Sent { room: string; body: string; at: number; outcome: 'posted' | 'asked' }

/** The text without what Radio takes out or turns into blanks when it stores one. */
function bare(text: string): string { return text.replace(/[\s\p{C}\p{Default_Ignorable_Code_Point}]+/gu, '') }

/** Whether the post Radio asked about was written: it stands in the room, or waits for the computer that keeps the room. `own`: this computer in the room's network, where Radio says. */
export function arrived(asked: Asked, { messages, outbox }: Pick<RoomRead, 'messages' | 'outbox'>, own?: Participant): boolean {
  const body = bare(asked.body)
  const same = (item: { kind: string; sentAt: number; body: string }) => item.kind === 'post' && item.sentAt >= asked.at && bare(item.body) === body
  // In a copy of a room another computer keeps, the person here is a `person` as everybody else is, so only the computer it came from tells whose post it is.
  return outbox.some(item => item.author.kind === 'human' && same(item))
    || messages.some(item => (item.author.kind === 'human' || (item.author.kind === 'person' && own !== undefined && item.participant?.fingerprint === own.fingerprint)) && same(item))
}
