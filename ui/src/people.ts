import { inQuotes } from './quotes'
import type { Member, Message, StatusLine } from './rooms'

export function isPerson(member: Member, person: string): boolean { return member.kind === 'human' && member.name === person }
export function authorName(member: Member, person: string): string { return isPerson(member, person) ? 'You' : member.name }
/** The kind to show beside a member's name, or null for the person, who reads as You. A name is its app's own word, so a name shown alone can pass for another member's. */
export function authorKind(member: Member, person: string): string | null { return isPerson(member, person) ? null : member.kind === 'human' ? 'person' : member.kind }
export function authorLabel(member: Member, person: string): string {
  const kind = authorKind(member, person)
  return kind === null ? authorName(member, person) : `${authorName(member, person)} · ${kind}`
}
export function authorInitial(member: Member, person: string): string { return isPerson(member, person) ? 'Y' : member.name.charAt(0).toUpperCase() }
const tones = ['bg-azure-lt', 'bg-purple-lt', 'bg-green-lt', 'bg-orange-lt', 'bg-pink-lt', 'bg-teal-lt', 'bg-indigo-lt', 'bg-cyan-lt']
export function authorTone(member: Member, person: string): string {
  if (isPerson(member, person)) return 'bg-yellow-lt'
  const key = `${member.kind}:${member.name}`
  let hash = 0
  for (let index = 0; index < key.length; index++) hash += key.charCodeAt(index)
  return tones[hash % tones.length]!
}
export function describeMessage(message: Pick<Message, 'kind' | 'author' | 'body' | 'quote' | 'hidden'>, person: string): string {
  if (message.hidden) return message.body
  const who = authorLabel(message.author, person)
  if (message.kind === 'status_set') return `${who} set ${message.body}`
  if (message.kind === 'status_clear') return `${who} cleared ${message.body}`
  if (message.kind === 'quote') return `${who} brought in ${message.quote?.result ? 'a result' : message.quote && message.quote.messages.length > 1 ? `${message.quote.messages.length} messages` : 'a quote'}`
  return `${who}: ${message.body}`
}

/** Whose computer a line came from, to follow the line, where badges have no room. Empty when Radio says none and for the person's own. */
export function fromWords(member: Member, participant: StatusLine['participant'], person: string): string {
  if (!participant || isPerson(member, person)) return ''
  const { name, fingerprint, vouched, duplicateName, sameFingerprint } = participant
  return [name === undefined ? '' : ` · ${inQuotes(name)}`, `${name === undefined ? ' ·' : ''} ${fingerprint}`, name !== undefined && !vouched ? ' · unverified' : '',
    duplicateName ? ' · name used by another computer too' : '', sameFingerprint ? " · another computer's key starts the same" : ''].join('')
}
export function describeLine(message: Message, person: string): string {
  return message.hidden ? message.body : describeMessage(message, person) + fromWords(message.author, message.participant, person)
}
