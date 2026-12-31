import type { RoomRead } from './rooms'

/** A post Radio asks the person about in its own alert. It is written once they say yes there, and nothing tells an app when they don't. */
export interface Asked { body: string; /** When it was sent, in whole seconds, as Radio's times on this computer may be. */ at: number }
/** What came of sending a post. `asked`: nothing is written until the person confirms it. */
export interface Sent { room: string; body: string; at: number; outcome: 'posted' | 'asked' }

/** The text without what Radio takes out or turns into blanks when it stores one. */
function bare(text: string): string { return text.replace(/[\s\p{C}\p{Default_Ignorable_Code_Point}]+/gu, '') }

/** Whether the post Radio asked about was written: it stands in the room, or waits for the computer that keeps the room. */
export function arrived(asked: Asked, { messages, outbox }: Pick<RoomRead, 'messages' | 'outbox'>): boolean {
  const body = bare(asked.body)
  // `person` too: in another computer's copy of the room the person here is one of the people in it.
  return [...messages, ...outbox].some(item => item.kind === 'post' && ['human', 'person'].includes(item.author.kind)
    && item.sentAt >= asked.at && bare(item.body) === body)
}
