import type { Member } from './rooms'

/** What Radio knows of the computer a message came from. Its name is its own word, unless somebody vouches for it. */
export interface Participant { fingerprint: string; name?: string; vouched: boolean; duplicateName: boolean }
export interface QuotedMessage { seq: number; authorHost: string; author: Member; participant?: Participant; sentAt: number; body: string }
/** Messages of another network's room, as Radio copied them when the person brought them in. All of it but the note is other people's words. */
export interface Quote {
  network: string
  networkName?: string
  scope: string
  room: string
  title: string
  messages: QuotedMessage[]
  leftOut: number
  note?: string
  assistantsMayRead: boolean
}

function object(value: unknown): value is Record<string, unknown> { return value !== null && typeof value === 'object' && !Array.isArray(value) }
function whole(value: unknown): value is number { return typeof value === 'number' && Number.isInteger(value) && value >= 0 }
function optional<T>(value: unknown, is: 'string' | 'boolean'): value is T | undefined { return value === undefined || typeof value === is }

function readParticipant(value: unknown): Participant | null {
  if (!object(value) || typeof value.fingerprint !== 'string' || !optional<string>(value.name, 'string')
    || !optional<string>(value.vouched_by, 'string') || !optional<boolean>(value.duplicate_name, 'boolean')) return null
  return { fingerprint: value.fingerprint, vouched: value.vouched_by !== undefined, duplicateName: value.duplicate_name ?? false,
    ...(value.name === undefined ? {} : { name: value.name }) }
}

function readQuoted(value: unknown): QuotedMessage | null {
  if (!object(value) || !whole(value.seq) || typeof value.author_host !== 'string' || !object(value.author)
    || typeof value.author.kind !== 'string' || typeof value.author.name !== 'string'
    || typeof value.sent_at !== 'number' || !Number.isFinite(value.sent_at) || typeof value.body !== 'string') return null
  const participant = value.participant === undefined ? undefined : readParticipant(value.participant)
  if (participant === null) return null
  return { seq: value.seq, authorHost: value.author_host, author: { kind: value.author.kind, name: value.author.name }, sentAt: value.sent_at, body: value.body,
    ...(participant === undefined ? {} : { participant }) }
}

/** Somebody else's name or title among this screen's own words: in quotes it can't close. */
export function inQuotes(text: string): string {
  // Keep the set in sync with DOUBLE_QUOTES in crates/radio/src/server.rs.
  return `“${text.replace(/[\u0022\u02ba\u02dd\u02ee\u05f4\u201c\u201d\u201e\u201f\u2033\u2036\u275d\u275e\u2760\u2e42\u3003\u301d\u301e\u301f\uff02\u{1f676}\u{1f677}\u{1f678}]/gu, "'")}”`
}

/** A quote as `read` gives it to the person, or null when this screen can't read it. */
export function readQuote(value: unknown): Quote | null {
  if (!object(value) || typeof value.network !== 'string' || !optional<string>(value.network_name, 'string') || typeof value.scope !== 'string'
    || typeof value.room !== 'string' || typeof value.title !== 'string' || !Array.isArray(value.messages) || !whole(value.left_out)
    || !optional<string>(value.note, 'string') || typeof value.assistants_may_read !== 'boolean') return null
  const messages = value.messages.map(readQuoted)
  if (!messages.every(message => message !== null)) return null
  return { network: value.network, scope: value.scope, room: value.room, title: value.title, messages, leftOut: value.left_out,
    assistantsMayRead: value.assistants_may_read, ...(value.network_name === undefined ? {} : { networkName: value.network_name }),
    ...(value.note === undefined ? {} : { note: value.note }) }
}
