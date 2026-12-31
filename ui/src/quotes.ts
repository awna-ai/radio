import { parseTurn, type Turn } from './panels'
import type { Member } from './rooms'

/** What Radio knows of the computer a message came from. Its name is its own word, unless somebody vouches for it. */
export interface Participant { fingerprint: string; name?: string; vouched: boolean; duplicateName: boolean; /** Another computer's key starts the same, so this one is whole. */ sameFingerprint?: true; /** In a shared room, which of the two networks it is of. */ network?: string }
export interface QuotedMessage { seq: number; authorHost: string; author: Member; participant?: Participant; sentAt: number; body: string; /** A result's turn by its parts, when its block reads. */ turn?: Turn }
/** What a deliberation had come to when the person brought in its result. Radio works it out; the answer and the seats' names are other people's words. */
export interface QuotedResult {
  outcome: string
  rounds: number
  /** There only when the seats agreed. */
  answer?: string | string[]
  /** The seats that held out, whom an agreement does not count. */
  holdouts: string[]
  /** Every seat by its name, one that took no turn too. In a quote brought into a network's room, seats Radio can't name there share one. */
  seats: string[]
}
/** How a deliberation ended or stood, in this screen's own words. One whose time ran out has no outcome, as one that went on. */
export function cameTo({ outcome, rounds }: Pick<QuotedResult, 'outcome' | 'rounds'>): string {
  const after = rounds === 1 ? 'after 1 round' : `after ${rounds} rounds`
  if (outcome === 'agreed') return `Agreed ${after}.`
  if (outcome === 'deadlock') return `No agreement: the seats stopped moving closer ${after}.`
  return `Nothing was agreed ${after}.`
}
/** Messages of another network's room, as Radio copied them when the person brought them in. All of it but the note is other people's words. */
export interface Quote {
  network: string
  networkName?: string
  scope: string
  room: string
  title: string
  /** A deliberation's result, whose `messages` are each seat's last turn. */
  result?: QuotedResult
  messages: QuotedMessage[]
  leftOut: number
  note?: string
  assistantsMayRead: boolean
}

function object(value: unknown): value is Record<string, unknown> { return value !== null && typeof value === 'object' && !Array.isArray(value) }
function whole(value: unknown): value is number { return typeof value === 'number' && Number.isInteger(value) && value >= 0 }
function strings(value: unknown): value is string[] { return Array.isArray(value) && value.every(item => typeof item === 'string') }
function optional<T>(value: unknown, is: 'string' | 'boolean'): value is T | undefined { return value === undefined || typeof value === is }

export function readParticipant(value: unknown): Participant | null {
  if (!object(value) || typeof value.fingerprint !== 'string' || !optional<string>(value.name, 'string')
    || !optional<string>(value.vouched_by, 'string') || !optional<boolean>(value.duplicate_name, 'boolean')
    || !optional<boolean>(value.same_fingerprint, 'boolean') || !optional<string>(value.network, 'string')) return null
  return { fingerprint: value.fingerprint, vouched: value.vouched_by !== undefined, duplicateName: value.duplicate_name ?? false,
    ...(value.name === undefined ? {} : { name: value.name }), ...(value.same_fingerprint ? { sameFingerprint: true as const } : {}),
    ...(value.network === undefined ? {} : { network: value.network }) }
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

function readQuotedResult(value: unknown): QuotedResult | null {
  if (!object(value) || typeof value.outcome !== 'string' || !whole(value.rounds) || !Array.isArray(value.authors)) return null
  const { answer, holdouts = [] } = value
  const seats = value.authors.map(seat => object(seat) ? seat.name : undefined)
  if (!strings(seats) || !strings(holdouts) || (answer !== undefined && (value.outcome !== 'agreed' || (typeof answer !== 'string' && !strings(answer))))) return null
  return { outcome: value.outcome, rounds: value.rounds, holdouts, seats, ...(answer === undefined ? {} : { answer }) }
}

/** A quoted turn by its parts, or null when its block doesn't read, or when its parts would show less than it says or nothing at all. */
function readTurn(body: string): Turn | null {
  const turn = parseTurn(body)
  if (!turn || turn.partial) return null
  // Radio takes no empty item and at most 12, so a longer list can't push the writer's name out of view.
  if (turn.items && (turn.items.length > 12 || turn.items.includes(''))) return null
  return turn.text || turn.items?.length || turn.draft || turn.agreeWith || turn.ratings?.length || turn.objections || turn.after ? turn : null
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
  const result = value.result === undefined ? undefined : readQuotedResult(value.result)
  if (result === null || !messages.every(message => message !== null)) return null
  if (result) for (const message of messages) {
    const turn = readTurn(message.body)
    if (turn) message.turn = turn
  }
  return { network: value.network, scope: value.scope, room: value.room, title: value.title, messages, leftOut: value.left_out,
    assistantsMayRead: value.assistants_may_read, ...(value.network_name === undefined ? {} : { networkName: value.network_name }),
    ...(result === undefined ? {} : { result }), ...(value.note === undefined ? {} : { note: value.note }) }
}
