import type { Member, Message, PanelState } from './rooms'

export interface Turn {
  text: string
  position: 'propose' | 'agree' | 'object'
  items?: string[]
  draft?: string
  agreeWith?: string
  ratings?: [seat: string, rating: number][]
  objections?: string
  /** What the seat wrote after its block. */
  after?: string
  /** The block says something these parts don't: a seat rated twice, or a value or a rated name of hidden characters or blanks only. */
  partial?: true
}
export interface RoundEntry { kind: 'turn' | 'interjection' | 'note'; message: Message; turn?: Turn }
export interface RoundGroup { number: number; entries: RoundEntry[]; label: string }

function block(body: string): { body: string; opening: number; end: number } | null {
  let start: number | null = null
  let opening = 0
  let length = 0
  let offset = 0
  let last: { body: string; opening: number; end: number } | null = null
  for (const raw of body.split('\n')) {
    const line = raw.replace(/\r$/, '')
    const ticks = line.match(/^`*/u)![0].length
    const rest = line.slice(ticks)
    if (start !== null) {
      if (ticks >= length && /^ *$/u.test(rest)) {
        last = { body: body.slice(start, Math.max(start, offset - 1)), opening, end: offset + raw.length }
        start = null
      }
    } else if (ticks >= 3 && /^deliberation *$/u.test(rest)) {
      start = offset + raw.length + 1
      opening = offset
      length = ticks
    }
    offset += raw.length + 1
  }
  return last
}
export function lastBlock(body: string): string | null { return block(body)?.body ?? null }
function clean(text: string): string {
  // Keep the room cleaner's set in sync with crates/radio-rooms/src/text.rs.
  return text.replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u00ad\u034f\u061c\u115f-\u1160\u17b4-\u17b5\u180b-\u180f\u200b-\u200f\u2028-\u202e\u2060-\u206f\u3164\ufe00-\ufe0f\ufeff\uffa0\ufff0-\ufffb\u{1bca0}-\u{1bca3}\u{1d173}-\u{1d17a}\u{e0000}-\u{e0fff}]/gu, ' ').trim()
}
const keys = ['position', 'items', 'draft', 'agree_with', 'ratings', 'objections']
export function parseTurn(body: string): Turn | null {
  const found = block(body)
  if (!found) return null
  const fields = new Map<string, unknown>()
  let rated = ''
  for (const line of found.body.split('\n')) {
    if (!line.trim()) continue
    const colon = line.indexOf(':')
    if (colon < 0) return null
    const key = line.slice(0, colon).trim()
    if (!keys.includes(key) || fields.has(key)) return null
    const value = line.slice(colon + 1).trim()
    if (key === 'ratings') rated = value
    let parsed: unknown = value
    try { if (/^["[{]/u.test(value)) parsed = JSON.parse(value) } catch { return null }
    fields.set(key, parsed)
  }
  const position = fields.get('position')
  if (position !== 'propose' && position !== 'agree' && position !== 'object') return null
  const turn: Turn = { text: body.slice(0, found.opening).trim(), position }
  if (fields.has('items')) {
    const items = fields.get('items')
    if (!Array.isArray(items) || !items.every(item => typeof item === 'string')) return null
    turn.items = items.map(clean)
  }
  for (const [key, property] of [['draft', 'draft'], ['agree_with', 'agreeWith'], ['objections', 'objections']] as const) {
    if (!fields.has(key)) continue
    const value = fields.get(key)
    if (typeof value !== 'string') return null
    turn[property] = clean(value)
    if (value && !turn[property]) turn.partial = true
  }
  if (turn.agreeWith !== undefined && position !== 'agree') return null
  if (fields.has('ratings')) {
    const ratings = fields.get('ratings')
    if (ratings === null || typeof ratings !== 'object' || Array.isArray(ratings)) return null
    turn.ratings = []
    for (const [seat, rating] of Object.entries(ratings)) {
      if (!Number.isInteger(rating) || rating < 0 || rating > 10) return null
      const name = clean(seat)
      if (!name) turn.partial = true
      turn.ratings.push([name, rating])
    }
    // JSON.parse keeps the last of two equal keys and rounds a long number, so compare what it kept with what was written.
    if (JSON.stringify(ratings).replace(/\s/gu, '') !== rated.replace(/\s/gu, '')) turn.partial = true
  }
  const after = body.slice(found.end).trim()
  if (after) turn.after = after
  return turn
}
export function sameMember(a: Member, b: Member): boolean { return a.kind === b.kind && a.name === b.name }
export function panelOpen(panel: PanelState): boolean { return panel.outcome === 'open' && !panel.expired }
export function outcomeWords(panel: PanelState): string {
  return panel.outcome === 'agreed' ? 'Agreed' : panel.outcome === 'deadlock' ? 'No agreement' : panel.expired ? "Time's up" : panel.outcome
}
export function timeBoxSeconds(word: string | undefined): number | undefined {
  return word === '15m' ? 900 : word === '1h' ? 3600 : undefined
}
export function groupRounds(messages: Message[], panel: PanelState): RoundGroup[] {
  const counted = new Map(panel.turns.flatMap(group => group.seqs.map(seq => [seq, group.round] as const)))
  const turns = [...counted].sort(([a], [b]) => a - b)
  const groups = new Map<number, RoundEntry[]>()
  const open = panelOpen(panel)
  let latest = 0
  let cursor = 0
  let last = 1
  for (const round of counted.values()) last = Math.max(last, round)
  for (const message of [...messages].sort((a, b) => a.seq - b.seq)) {
    while (cursor < turns.length && turns[cursor]![0] < message.seq) latest = turns[cursor++]![1]
    const round = counted.get(message.seq)
    const turn = round === undefined ? null : parseTurn(message.body)
    const current = latest > panel.round ? latest : latest + 1
    const number = round ?? turns[cursor]?.[1] ?? (open ? current : Math.min(current, last))
    const entries = groups.get(number) ?? []
    entries.push({ kind: round !== undefined ? (turn ? 'turn' : 'note') : message.kind === 'post' && ['human', 'person'].includes(message.author.kind) ? 'interjection' : 'note', message, ...(turn ? { turn } : {}) })
    groups.set(number, entries)
  }
  for (const round of counted.values()) if (!groups.has(round)) groups.set(round, [])
  if (open && !groups.has(panel.round + 1)) groups.set(panel.round + 1, [])
  return [...groups].sort(([a], [b]) => a - b).map(([number, entries]) => {
    const count = panel.turns.find(round => round.round === number)?.seqs.length ?? 0
    const status = open && number === panel.round + 1 ? 'in progress' : count === panel.seats.length ? 'everyone posted' : `${count} of ${panel.seats.length} posted`
    return { number, entries, label: `Round ${number} · ${status}` }
  })
}
