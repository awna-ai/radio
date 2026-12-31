import { readLinks, type LinkAsk, type Network, type NetworkLink } from './networks'
import { refusalWords } from './refusals'
import { callRadio, RadioError, unreadableMessage, type RadioTransport } from './transport'

/** A step of the person's on one network's links. Radio takes the first three only once the person says yes in its own alert, the others at once. `to` is what the asked network's founder signed. */
export type LinkStep = { kind: 'ask'; other: string } | { kind: 'agree'; computer: string; entry: string } | { kind: 'mark'; entry: string; scope: 'internal' | 'external' }
  | { kind: 'decline'; computer: string; entry: string } | { kind: 'cancel'; to: string } | { kind: 'unlink'; entry: string }
export function asksFirst(step: LinkStep): boolean { return !['decline', 'cancel', 'unlink'].includes(step.kind) }

const notLinked = "the network isn't linked with that one, and hasn't asked it"
/** Radio only says that it asks. An answer without that is of a Radio that did it at once, so it is no answer here. */
async function ask(transport: RadioTransport, op: string, request: Record<string, unknown>): Promise<void> {
  const { confirming } = await callRadio(transport, op, request)
  if (confirming !== true) throw new RadioError(op, 'unreadable', unreadableMessage)
}
export async function takeStep(transport: RadioTransport, network: string, step: LinkStep): Promise<void> {
  if (step.kind === 'ask') return ask(transport, 'network_link_request', { network, other: step.other })
  if (step.kind === 'agree') return ask(transport, 'network_link_accept', { network, computer: step.computer, entry: step.entry })
  if (step.kind === 'mark') return ask(transport, 'network_link_mark', { network, entry: step.entry, scope: step.scope })
  if (step.kind === 'cancel') {
    // The same op ends the link once the other founder agreed, for everyone, so the ask has to wait still.
    const { links, asks } = await readLinks(transport, network)
    if (standing(step, links, asks) !== 'asked') throw new RadioError('network_link_unlink', 'refused', notLinked)
    await callRadio(transport, 'network_link_unlink', { network, entry: step.to })
  } else if (step.kind === 'decline') await callRadio(transport, 'network_link_decline', { network, computer: step.computer, entry: step.entry })
  else await callRadio(transport, 'network_link_unlink', { network, entry: step.entry })
}

/** The part of a network's links that a step changes, as a word to compare. It reads otherwise once the step was taken. */
export function standing(step: LinkStep, links: NetworkLink[], asks: LinkAsk[]): string {
  if (step.kind === 'ask') return links.some(link => link.network === step.other && link.agreed) ? 'linked' : asks.some(item => item.own && item.network === step.other) ? 'asked' : 'apart'
  if (step.kind === 'cancel') return asks.some(item => item.own && item.to === step.to) && !links.some(link => link.entry === step.to && link.agreed) ? 'asked' : 'gone'
  if (step.kind === 'agree') return asks.some(item => !item.own && item.computer === step.computer && item.entry === step.entry) ? 'asked' : 'gone'
  const at = [...asks.filter(item => !item.own), ...links].find(item => item.entry === step.entry)
  return at ? at.whyNot ?? 'fits' : 'gone'
}

/** Which networks may link with each other: the personal one counts as internal. */
export function kindOf(scope: string): 'private' | 'external' | null {
  return scope === 'personal' || scope === 'internal' ? 'private' : scope === 'external' ? 'external' : null
}
/** The networks this computer is in besides `network`, that it isn't linked with and hasn't asked, and whether the two may link. */
export function linkable(network: Network, networks: Network[], links: NetworkLink[], asks: LinkAsk[]): { network: Network; fits: boolean }[] {
  return networks.filter(other => other.id !== network.id && other.state === 'member' && kindOf(other.scope) !== null && standing({ kind: 'ask', other: other.id }, links, asks) === 'apart')
    .map(other => ({ network: other, fits: kindOf(other.scope) === kindOf(network.scope) }))
}

const changed = () => 'One of the two networks changed meanwhile, or this no longer waits. Look at it again.'
/** What a refusal means here, where it isn't what a refused post means. */
export const said = new Map<string, (network: string) => string>([
  ["only the network's founder links it with another", network => `Only the founder of ${network} can do this, on the founder's own computer.`],
  ["that network didn't ask to link", changed],
  [notLinked, changed],
  ['those networks are linked already', () => 'The two are linked already.'],
  ['an internal and an external network never link', () => 'You treat one of the two as internal and the other as external, and those never link.'],
  ["this computer isn't in that network, so it has no mark for it", () => "Radio doesn't know how you treat the other network. Say first whether it is internal or external."],
  ['say whether the network this computer joined is internal or external first', () => 'You never said whether a network this computer joined is internal or external. Say that first.'],
  ['a shared computer never links networks', () => 'This is a shared computer, which never links networks.'],
  ['too many asks to link are open; at most 8', network => `${network} has 8 open asks to link, the most there may be. Cancel one first.`],
  ['too many linked networks; at most 8', network => `${network} is linked with 8 networks, the most there may be. Unlink one first.`],
  ['that network has a newer founder than the one who signed this', () => 'That network has a new founder since, so this no longer holds. It has to be asked again.'],
  ['that network is linked here under another founder; unlink it first', () => 'That network is linked here under an earlier founder. Unlink it first.'],
  ["a network linked before isn't known on this computer; unlink it first", network => `Radio doesn't know one of the networks that ${network} is linked with. Unlink that one first.`],
  ['this computer has no record of that network under that founder', () => "Radio doesn't know that network under this founder yet. Try again in a few minutes."],
  ['this computer has that network in its own list, and its mark there counts', () => 'This computer is in that network itself, so how you treat it there counts.'],
  ["that network was personal here; it can't be another kind", () => "That network was your personal one on this computer, so it can't be another kind here."],
  ['a relay change for this network is still running', () => "Radio is still telling this network's relay about a change. Try again in a moment."],
  ['that change already waits for confirmation', () => 'Radio is asking you about this already. Answer its own alert.'],
  ["this computer cannot show Radio's confirmation", () => "Radio must ask you about this first, and it can't ask on this computer."],
])
/** What a person reads when Radio didn't take a step. `network` is what the screen calls the one whose links they are. */
export function linkRefusalWords(reason: unknown, step: LinkStep, network: string): string {
  const { kind, message } = reason as RadioError
  // Radio may have taken a request that it didn't answer in time.
  if (kind === 'unreachable') return asksFirst(step) ? "Radio didn't answer. Nothing changes unless you say so in its own alert, should that still show."
    : "Radio didn't answer, so this may have been done or not. See which before you try again."
  if (kind === 'unreadable') return "Radio's answer couldn't be read. See whether anything changed before you try again."
  return said.get(message)?.(network) ?? refusalWords(message, network)
}
