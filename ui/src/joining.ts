import { callRadio, RadioError, unreadableMessage, type RadioTransport } from './transport'

/** What an invite code says of itself. Whoever made it wrote it, and only Radio can tell whether it still works. */
export interface InviteCode { kind: 'personal' | 'other'; /** The start of the maker's key. */ fingerprint: string; /** The relays' hosts. A personal code has none. */ relays: string[] }

/** The most characters of a code. */
const codeMost = 2048
/** A copied code may have been broken over lines. */
export function wholeCode(text: string): string { return text.replace(/\s+/g, '') }
/** Reads a code as far as the person needs to see before they use it, or null for what isn't one. */
export function readCode(code: string): InviteCode | null {
  const [kind, network, maker, secret, hints, ...rest] = code.split('.')
  if (code.length > codeMost || rest.length || !secret || !hints || ![network, maker].every(key => /^[0-9a-f]{64}$/.test(key ?? ''))) return null
  const fingerprint = maker!.slice(0, 16)
  if (kind === 'rj1') return { kind: 'personal', fingerprint, relays: [] }
  if (kind !== 'rn1') return null
  try {
    const { relays } = JSON.parse(atob(hints.replaceAll('-', '+').replaceAll('_', '/')))
    // The host alone: a path can hold anything that prints.
    const hosts = (relays as unknown[]).map(relay => typeof relay === 'string' ? /^https:\/\/([a-z0-9.-]+(?::\d{1,5})?)(?:\/|$)/.exec(relay)?.[1] : undefined)
    return hosts.includes(undefined) ? null : { kind: 'other', fingerprint, relays: [...new Set(hosts as string[])] }
  } catch { return null }
}

/** The network this computer joined. `confirming` is whether Radio asks the person whether it is internal. */
export interface Joined { id: string; name: string; scope: string; confirming: boolean }
/** Asks to join with a code, under a name where the person gave one. Null while nobody has let this computer in yet. */
export async function askToJoin(transport: RadioTransport, code: string, name?: string): Promise<Joined | null> {
  const { waiting, network, confirming } = await callRadio(transport, 'network_join', { code, ...(name === undefined ? {} : { name }) })
  if (waiting === true) return null
  const { id, name: called, scope } = (network ?? {}) as Record<string, unknown>
  if (typeof id !== 'string' || typeof called !== 'string' || typeof scope !== 'string') throw new RadioError('network_join', 'unreadable', unreadableMessage)
  return { id, name: called, scope, confirming: confirming === true }
}

/** The most internal and external networks a computer can have, those it left and hasn't deleted included. */
export const networksMost = 8
/** Radio's refusal of a relay the person hasn't marked. */
export const relayNotMarked = 'a relay this network uses is not marked as yours'
const nobodyAnswered = ['the computer could not be reached', 'the computer did not answer', 'the network store is busy']
/** Whether asking again later may go better: nobody said no. */
export function unanswered({ kind, message }: RadioError): boolean { return kind === 'unreachable' || nobodyAnswered.includes(message) }

const said = new Map<string, string>([
  ['not a join code', "This isn't a whole invite code. Copy it again, from its first letter to its last."],
  ['the join code has no address to dial', "This code doesn't say how to reach the computer that made it. Ask for a new one."],
  ['the computer could not be reached', "The computer that made this code couldn't be reached. It must be on, with Radio running, and the two must reach each other, or a relay between them must let a new computer through. Try again later."],
  ['the computer did not answer', "The computer that made this code didn't answer. Try again later."],
  ['the join was refused', 'The computer that made this code refused. The code may have run out, been used or been cancelled, or they said no. Ask for a new one.'],
  ['the join answer is not valid', "The answer to this code wasn't that network's own, so this computer didn't join. Ask for a new code."],
  ['not a display name', "Radio can't show that name. Use at most 64 letters, fewer with accents or emoji, and no hidden characters."],
  ['already a member of that network', 'This computer is in that network already.'],
  ['already in a personal network', 'This computer is in a personal network already, and can be in only one.'],
  ['that network was left', "This computer left that network and still keeps its rooms. Delete it here first, on that network's page, then ask for a new code."],
  ['this computer was removed from that network', "This computer was removed from that network. Leave it, then delete it here, both on that network's page. Then ask for a new code."],
  ['too many networks; at most 8 besides the personal one', 'This computer has 8 networks already, the most it can have besides your own computers. Leave one first, then delete it here, on its page.'],
  ['that network was personal here; it can\'t be another kind', 'This was a personal network on this computer, so it can\'t be joined as another kind.'],
  ['that network was external here; it can\'t be a personal network', "This network was marked external on this computer, so it can't be your personal one."],
  ['that network has the id of a personal network this computer left, but other keys', 'This code passes for a personal network this computer was in, but has other keys. Don\'t use it.'],
  ["this computer still holds rooms of a network with that id, and not that network's keys", "This computer still holds rooms of that network, but not its keys, so Radio can't tell whether it is the same one."],
  ["this computer's name breaks the computer-name rule; restart Radio with --name", "This computer's name can't be used in a network. Restart Radio with another one, with --name."],
  ['this computer has no link address', "This computer has no address yet where your other computers can reach it. Give it one first, with 'radio link address add'."],
  ['this computer is shared; join with --shared', 'This is a shared computer, which joins networks only from its own command line.'],
])
export function joinRefusalWords(message: string): string { return said.get(message) ?? `Radio refused it: ${message}` }
