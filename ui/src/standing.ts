import type { Network } from './networks'
import { readParticipant, type Participant } from './quotes'
import { refusalWords } from './refusals'
import { callRadio, RadioError, unreadableMessage, type RadioTransport } from './transport'

/** A mark of this computer's on a network, with the value the person asks for. Radio changes one only in its own alert. */
export type Mark = { kind: 'scope'; scope: 'internal' | 'external' } | { kind: 'direct'; port: number | null } | { kind: 'together'; on: boolean }
export type MarkKind = Mark['kind']

/** Radio only says that it asks. An answer without that is of a Radio that changed it at once, so it is no answer here. */
async function ask(transport: RadioTransport, op: string, request: Record<string, unknown>): Promise<void> {
  const { confirming } = await callRadio(transport, op, request)
  if (confirming !== true) throw new RadioError(op, 'unreadable', unreadableMessage)
}
export function askMark(transport: RadioTransport, network: string, mark: Mark): Promise<void> {
  if (mark.kind === 'scope') return ask(transport, 'network_scope_set', { network, scope: mark.scope })
  if (mark.kind === 'direct') return ask(transport, 'network_direct_set', { network, port: mark.port })
  return ask(transport, 'network_work_together_set', { network, on: mark.on })
}
/** Whether the network reads as the person asked. Of working together it says only what holds for everyone in it. */
export function reads(network: Network, mark: Mark): boolean {
  if (mark.kind === 'scope') return network.scope === mark.scope
  if (mark.kind === 'direct') return (network.port ?? null) === mark.port
  return network.worksTogether === mark.on
}

/** Radio's own port for the person's computers is 7341. */
const firstPort = 7342
/** A port for direct connections that no network of this computer has. */
export function freePort(networks: Network[]): number {
  let port = firstPort
  while (networks.some(network => network.port === port)) port++
  return port
}

/** The most bytes of a name in a network, as Radio stores it. */
const nameMost = 64
export function nameFits(name: string): boolean {
  const kept = name.trim().replace(/\s+/g, ' ').normalize('NFC')
  return kept !== '' && new TextEncoder().encode(kept).length <= nameMost
}
/** Changes this computer's name in a network at once, and answers it as the others see it. */
export async function setName(transport: RadioTransport, network: string, name: string): Promise<Participant> {
  const { network_participant: entry } = await callRadio(transport, 'network_name_set', { network, name })
  const participant = readParticipant((entry as { participant?: unknown } | undefined)?.participant)
  if (participant === null) throw new RadioError('network_name_set', 'unreadable', unreadableMessage)
  return participant
}

/** Leaves a network at once. Its rooms stay on this computer, read only. */
export async function leaveNetwork(transport: RadioTransport, network: string): Promise<void> { await callRadio(transport, 'network_leave', { network }) }
/** Deletes a left network from this computer at once, with its rooms and its keys. */
export async function deleteLeft(transport: RadioTransport, network: string): Promise<void> { await callRadio(transport, 'network_forget', { network }) }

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
/** What a refusal means here, where it isn't what a refused post means. */
const said = new Map<string, (network: string) => string>([
  ['that change already waits for confirmation', () => 'Radio is asking you about this already, maybe for another choice. Answer its own alert first.'],
  ["this computer cannot show Radio's confirmation", () => onlyStopped],
  ["a shared computer's marks change only at its own command line", () => "This is a shared computer, so this changes only at its own command line."],
  ['a shared computer deletes that only at its own command line', () => 'This is a shared computer, which deletes that only at its own command line.'],
  ['that network was left', gone], ['this computer was removed from that network', gone], ['no such network', gone],
  ['this computer has no link address', () => 'This computer has no link address yet, which a direct connection needs. Give it one first: run radio link address add with its address in a terminal.'],
  ['another network holds that port', () => 'Another network of this computer took that port meanwhile. Try again.'],
  ['not a display name', () => "Radio doesn't take this name. It can't hold hidden characters."],
  ['a relay change for this network is still running', () => "Radio is still telling this network's relay about a change. Try again in a moment."],
  ['leave the network first', () => 'This computer is in that network again, so nothing was deleted.'],
])
/** What a person reads when Radio didn't do what they asked here. `network` is what the screen calls it. */
export function standingWords(reason: unknown, network: string): string {
  const { kind, message } = reason as RadioError
  if (kind === 'unreachable') return "Radio isn't reachable, so nothing was asked or changed."
  if (kind === 'unreadable') return "Radio's answer couldn't be read. See whether anything changed before you try again."
  return said.get(message)?.(network) ?? refusalWords(message, network)
}
