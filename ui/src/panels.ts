import type { Member, Message, PanelState } from './rooms'

export interface Turn { text: string; position: 'propose' | 'agree' | 'object'; items?: string[]; draft?: string; agreeWith?: string; objections?: string }
export interface RoundEntry { kind: 'turn' | 'interjection' | 'note'; message: Message; turn?: Turn }
export interface RoundGroup { number: number; entries: RoundEntry[]; label: string }

function block(body: string): { body: string; opening: number } | null {
  let start: number | null = null
  let opening = 0
  let length = 0
  let offset = 0
  let last: { body: string; opening: number } | null = null
  for (const raw of body.split('\n')) {
    const line = raw.replace(/\r$/, '')
    const ticks = line.match(/^`*/u)![0].length
    const rest = line.slice(ticks)
    if (start !== null) {
      if (ticks >= length && /^ *$/u.test(rest)) {
        last = { body: body.slice(start, Math.max(start, offset - 1)), opening }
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
export function parseTurn(body: string): Turn | null {
  const found = block(body)
  if (!found) return null
  const fields = new Map<string, unknown>()
  for (const line of found.body.split('\n')) {
    if (!line.trim()) continue
    const colon = line.indexOf(':')
    if (colon < 0) return null
    const key = line.slice(0, colon).trim()
    const value = line.slice(colon + 1).trim()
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
    turn.items = items
  }
  for (const [key, property] of [['draft', 'draft'], ['agree_with', 'agreeWith'], ['objections', 'objections']] as const) {
    if (!fields.has(key)) continue
    const value = fields.get(key)
    if (typeof value !== 'string') return null
    turn[property] = value
  }
  return turn
}
export function sameMember(a: Member, b: Member): boolean { return a.kind === b.kind && a.name === b.name }
export function panelOpen(panel: PanelState): boolean { return panel.outcome === 'open' && !panel.expired }
export function outcomeWords(panel: PanelState): string {
  return panel.outcome === 'agreed' ? 'Agreed' : panel.outcome === 'deadlock' ? 'No agreement' : panel.expired ? "Time's up" : panel.outcome
}
export function groupRounds(messages: Message[], panel: PanelState): RoundGroup[] {
  const groups: RoundGroup[] = []
  let entries: RoundEntry[] = []
  let posted: Member[] = []
  for (const message of [...messages].sort((a, b) => a.seq - b.seq)) {
    const turn = message.kind === 'post' && panel.seats.some(seat => sameMember(seat, message.author)) ? parseTurn(message.body) : null
    if (turn && posted.some(seat => sameMember(seat, message.author))) {
      const trailing = entries.splice(entries.findLastIndex(entry => entry.kind === 'turn') + 1)
      groups.push({ number: 0, entries, label: '' }); entries = trailing; posted = []
    }
    if (turn) posted.push(message.author)
    entries.push({ kind: turn ? 'turn' : message.kind === 'post' && message.author.kind === 'human' ? 'interjection' : 'note', message, ...(turn ? { turn } : {}) })
  }
  if (entries.length) groups.push({ number: 0, entries, label: '' })
  const open = panelOpen(panel)
  const last = open && panel.posted.length ? panel.round + 1 : panel.round
  // Messages carry no round; infer boundaries from repeated seats and align to Radio's current round.
  groups.forEach((group, index) => { group.number = last - groups.length + index + 1 })
  if (open && !panel.posted.length) {
    const previous = groups.at(-1)
    const lastTurn = previous?.entries.findLastIndex(entry => entry.kind === 'turn') ?? -1
    const waiting = previous ? previous.entries.splice(lastTurn + 1) : []
    if (previous && !previous.entries.length) groups.pop()
    groups.push({ number: panel.round + 1, entries: waiting, label: '' })
  }
  const first = groups.findIndex(group => group.number >= 1)
  if (first > 0) {
    groups[first].entries.unshift(...groups.slice(0, first).flatMap(group => group.entries))
    groups.splice(0, first)
  } else if (first < 0 && groups.length) {
    const entries = groups.flatMap(group => group.entries)
    groups.splice(0, groups.length, { number: 1, entries, label: '' })
  }
  return groups.map(group => {
    const count = panel.seats.filter(seat => group.entries.some(entry => entry.kind === 'turn' && sameMember(seat, entry.message.author))).length
    const status = open && group.number === panel.round + 1 ? 'in progress' : count === panel.seats.length ? 'everyone posted' : `${count} of ${panel.seats.length} posted`
    return { ...group, label: `Round ${group.number} · ${status}` }
  })
}
