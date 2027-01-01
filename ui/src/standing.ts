import type { Network } from './networks'
import { refusalWords } from './refusals'
import { callRadio, RadioError, unreadableMessage, type RadioTransport } from './transport'

/** What the person can change of how this computer stands in a network, with what they ask for. Radio changes none of it but in its own alert. */
export type Mark = { kind: 'scope'; scope: 'internal' | 'external' } | { kind: 'direct'; port: number | null } | { kind: 'together'; on: boolean }
  /** Its name there. */
  | { kind: 'name'; name: string }
  /** Leaving keeps the rooms here, read only. Deleting a left network takes them, and its keys. */
  | { kind: 'leaving' } | { kind: 'deleting' }
export type MarkKind = Mark['kind']

/** Radio only says that it asks. An answer without that is of a Radio that changed it at once, so it is no answer here. */
async function ask(transport: RadioTransport, op: string, request: Record<string, unknown>): Promise<void> {
  const { confirming } = await callRadio(transport, op, request)
  if (confirming !== true) throw new RadioError(op, 'unreadable', unreadableMessage)
}
/** The first protocol minor of Radio's that asks the person about a name, a leave and a delete. An older one does each when asked. */
const asksFrom = 83
const tooOld = 'this Radio does that without asking'
async function askNewer(transport: RadioTransport, op: string, request: Record<string, unknown>): Promise<void> {
  const { about } = await callRadio(transport, 'about')
  const minor = (about as { protocol?: { minor?: unknown } } | undefined)?.protocol?.minor
  if (!(typeof minor === 'number' && minor >= asksFrom)) throw new RadioError(op, 'refused', tooOld)
  return ask(transport, op, request)
}
export function askMark(transport: RadioTransport, network: string, mark: Mark): Promise<void> {
  if (mark.kind === 'scope') return ask(transport, 'network_scope_set', { network, scope: mark.scope })
  if (mark.kind === 'direct') return ask(transport, 'network_direct_set', { network, port: mark.port })
  if (mark.kind === 'together') return ask(transport, 'network_work_together_set', { network, on: mark.on })
  if (mark.kind === 'name') return askNewer(transport, 'network_name_set', { network, name: mark.name })
  return askNewer(transport, mark.kind === 'leaving' ? 'network_leave' : 'network_forget', { network })
}
/** Whether the network reads as the person asked, with the name this computer has there. Of working together it says only what holds for everyone in it. */
export function reads(network: Network, mark: Mark, name: string | undefined): boolean {
  if (mark.kind === 'scope') return network.scope === mark.scope
  if (mark.kind === 'direct') return (network.port ?? null) === mark.port
  if (mark.kind === 'together') return network.worksTogether === mark.on
  // Once it is left or deleted, `changes` says so.
  return mark.kind === 'name' && name === cleanName(mark.name)
}
/** Whether the network can still be changed so. */
export function changes(network: Network, kind: MarkKind): boolean {
  if (kind === 'leaving') return network.state !== 'left'
  return network.state === (kind === 'deleting' ? 'left' : 'member')
}

/** Radio's own port for the person's computers is 7341. */
const firstPort = 7342
/** A port for direct connections that no network of this computer has, and none of `asked`, which wait for the person's yes. */
export function freePort(networks: Network[], asked: number[]): number {
  let port = firstPort
  while (asked.includes(port) || networks.some(network => network.port === port)) port++
  return port
}

/** The most bytes of a name in a network, as Radio stores it. */
const nameMost = 64
/** A name as Radio keeps it. */
export function cleanName(name: string): string { return name.trim().replace(/\s+/g, ' ').normalize('NFC') }
export function nameFits(name: string): boolean {
  const kept = cleanName(name)
  return kept !== '' && new TextEncoder().encode(kept).length <= nameMost
}
/** What this computer keeps of a network that isn't in Radio's list any more. Its name and scope went with its row. */
export interface Kept { network: string; rooms: number; keys: boolean; external: boolean }
/** The most of them this screen lists. */
export const keptMost = 100
export async function readKept(transport: RadioTransport): Promise<Kept[]> {
  const { left_networks: list } = await callRadio(transport, 'network_left_list', { limit: keptMost })
  const unreadable = () => new RadioError('network_left_list', 'unreadable', unreadableMessage)
  if (!Array.isArray(list)) throw unreadable()
  return list.map((entry): Kept => {
    if (entry === null || typeof entry !== 'object' || typeof entry.network !== 'string' || !Number.isSafeInteger(entry.rooms) || entry.rooms < 0) throw unreadable()
    return { network: entry.network, rooms: entry.rooms, keys: entry.keys === true, external: entry.external === true }
  })
}
export function askDeleteKept(transport: RadioTransport, network: string): Promise<void> { return ask(transport, 'network_left_delete', { network }) }

const onlyStopped = "Radio can't ask you on this computer, so this changes only with the radio command, while Radio is stopped."
const gone = (network: string) => `This computer isn't in ${network} any more.`
const lets = (network: string) => `This computer doesn't let people into ${network} any more.`
/** What a refusal means here, where it isn't what a refused post means. */
const said = new Map<string, (network: string) => string>([
  ['that change already waits for confirmation', () => 'Radio is asking you about this already, maybe for another choice. Answer its own alert first.'],
  ["this computer cannot show Radio's confirmation", () => onlyStopped],
  ["a shared computer's marks change only at its own command line", () => "This is a shared computer, so this changes only at its own command line."],
  ['a shared computer changes that only at its own command line', () => 'This is a shared computer, so this changes only at its own command line.'],
  ['a shared computer deletes that only at its own command line', () => 'This is a shared computer, which deletes that only at its own command line.'],
  ['that network was left', gone], ['this computer was removed from that network', gone],
  ['this computer has no link address', () => 'This computer has no link address yet, which a direct connection needs. Give it one first: run radio link address add with its address in a terminal.'],
  ['another network holds that port', () => 'Another network of this computer took that port meanwhile. Try again.'],
  ['not a display name', () => "Radio doesn't take this name. It can't hold hidden characters."],
  ['a relay change for this network is still running', () => "Radio is still telling this network's relay about a change. Try again in a moment."],
  [tooOld, () => "This Radio is too old to ask you about this first, so nothing was changed. Restart it with a newer version."],
  ['too many open join codes', () => '64 codes are open here, the most there can be. Cancel one first.'],
  ['only the founder or an admitter makes a code with more than one use', lets], ['only the founder or an admitter lets a computer into a network', lets], ['only the founder or an admitter does that', lets],
  ['that computer is not waiting to join here', () => "They don't wait here any more."], ['no such computer', () => "They don't wait here any more."],
  ['the computer was removed', () => 'They were removed from this network.'],
  ['too many admissions this hour', () => 'This computer has let in as many as it may this hour. Try again later.'],
  ['the join request is not signed', () => "Radio can't tell that this ask is theirs, so it let nobody in. Have them ask again."],
  ['that computer shows another name', () => 'They changed their name meanwhile, so nothing was signed. Look at the new one first.'],
  ['not a member', network => `They aren't in ${network} any more.`],
  ['nothing to take back', () => "This computer doesn't vouch for them any more."],
  ['leave the network first', () => 'This computer is in that network again, so nothing was deleted.'],
])
/** What Radio does when it is asked, with no alert. */
const atOnce = ['network_code_create', 'network_code_revoke', 'network_computer_accept', 'network_computer_block', 'network_vouch', 'network_vouch_remove']
/** What a person reads when Radio didn't do what they asked here. `network` is what the screen calls it. */
export function standingWords(reason: unknown, network: string): string {
  const { op, kind, message } = reason as RadioError
  // Radio may have taken a request that it didn't answer in time.
  if (kind === 'unreachable') return atOnce.includes(op) ? "Radio didn't answer, so this may have been done or not. See which before you try again."
    : "Radio didn't answer. Nothing changes unless you say so in its own alert, should that still show."
  if (kind === 'unreadable') return "Radio's answer couldn't be read. See whether anything changed before you try again."
  return said.get(message)?.(network) ?? refusalWords(message, network)
}
