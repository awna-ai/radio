import type { Member, Message } from './rooms'

export function authorName(member: Member): string { return member.kind === 'human' ? 'You' : member.name }
export function authorInitial(member: Member): string { return member.kind === 'human' ? 'Y' : member.name.charAt(0).toUpperCase() }
const tones = ['bg-azure-lt', 'bg-purple-lt', 'bg-green-lt', 'bg-orange-lt', 'bg-pink-lt', 'bg-teal-lt', 'bg-indigo-lt', 'bg-cyan-lt']
export function authorTone(member: Member): string {
  if (member.kind === 'human') return 'bg-yellow-lt'
  const key = `${member.kind}:${member.name}`
  let hash = 0
  for (let index = 0; index < key.length; index++) hash += key.charCodeAt(index)
  return tones[hash % tones.length]
}
export function describeMessage(message: Pick<Message, 'kind' | 'author' | 'body'>): string {
  const who = authorName(message.author)
  if (message.kind === 'status_set') return `${who} set ${message.body}`
  if (message.kind === 'status_clear') return `${who} cleared ${message.body}`
  return `${who}: ${message.body}`
}
