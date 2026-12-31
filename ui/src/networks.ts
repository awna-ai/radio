import { readParticipant, type Participant } from './quotes'
import { callRadio, RadioError, unreadableMessage, type RadioTransport } from './transport'

/** A network this computer is in, or was. */
export interface Network { id: string; name: string; scope: string; state: string; worksTogether: boolean; direct: boolean; full: boolean }
/** The rooms of one network, or this computer's own. */
export interface RoomGroup<T> { id: string; label: string; scope: string; network: Network | null; rooms: T[] }

export const local = 'local'

/** Whether a room holds other people's words, which a moderator can hide and a key goes with. */
export function shared(scope: string): boolean { return scope !== local && scope !== 'personal' }

export async function readNetworks(transport: RadioTransport): Promise<Network[]> {
  const { networks } = await callRadio(transport, 'network_list')
  const unreadable = () => new RadioError('network_list', 'unreadable', unreadableMessage)
  if (!Array.isArray(networks)) throw unreadable()
  return networks.map((entry): Network => {
    if (entry === null || typeof entry !== 'object' || [entry.id, entry.name, entry.scope, entry.state].some(value => typeof value !== 'string')
      || typeof entry.work_together !== 'boolean') throw unreadable()
    return { id: entry.id, name: entry.name, scope: entry.scope, state: entry.state, worksTogether: entry.work_together,
      direct: entry.direct_port !== undefined && entry.direct_port !== null, full: entry.rooms_full === true }
  })
}

/** What to call a network. Two of one name also show how their ids start, and so does one Radio no longer lists. */
export function networkLabel(id: string, networks: Network[]): string {
  const network = networks.find(item => item.id === id)
  if (!network) return `Network ${id.slice(0, 8)}`
  if (network.scope === 'personal') return networks.some(item => item.scope === 'personal' && item.id !== id) ? `Your computers (${network.name})` : 'Your computers'
  return networks.some(item => item.name === network.name && item.id !== id) ? `${network.name} (${id.slice(0, 8)})` : network.name
}

const trust = [local, 'personal', 'internal', 'external']
function rank(scope: string): number { return trust.includes(scope) ? trust.indexOf(scope) : trust.length }

/** Rooms by network, the most trusted first, then in the order Radio lists the networks. The rooms of each keep their order. */
export function groupRooms<T extends { network: string; scope: string }>(rooms: T[], networks: Network[]): RoomGroup<T>[] {
  const groups = new Map<string, RoomGroup<T>>()
  for (const room of rooms) {
    const group = groups.get(room.network)
    if (group) { group.rooms.push(room); continue }
    const network = networks.find(item => item.id === room.network) ?? null
    groups.set(room.network, { id: room.network, network, scope: network?.scope ?? room.scope, rooms: [room],
      label: room.network === local ? 'This computer' : networkLabel(room.network, networks) })
  }
  const place = (group: RoomGroup<T>) => { const index = networks.findIndex(item => item.id === group.id); return index < 0 ? networks.length : index }
  return [...groups.values()].sort((a, b) => rank(a.scope) - rank(b.scope) || place(a) - place(b) || (a.id < b.id ? -1 : 1))
}

/** Pages of a network's computers read to find this one, so a very large network can't keep the screen busy. */
const ownPages = 10
/** Who this computer is in an internal or external network, or null where that isn't found. */
export async function readOwn(transport: RadioTransport, network: string): Promise<Participant | null> {
  const op = 'network_participant_list'
  const unreadable = () => new RadioError(op, 'unreadable', unreadableMessage)
  let after: string | undefined
  for (let page = 0; page < ownPages; page++) {
    const { network_participants: list } = await callRadio(transport, 'network_participant_list', { network, limit: 1000, ...(after === undefined ? {} : { after }) })
    if (!Array.isArray(list)) throw unreadable()
    const own = list.find(entry => entry?.own === true)
    if (own) return readParticipant(own.participant)
    if (list.length < 1000) return null
    after = list[list.length - 1]?.computer
    if (typeof after !== 'string') throw unreadable()
  }
  return null
}

/** Whether this computer opened a room of an internal or external network. A computer's name there is made from its key, whose start `own` has. */
export function openedHere(room: { home: string }, own: Participant | undefined): boolean {
  return own !== undefined && room.home.startsWith(`m-${own.fingerprint.slice(0, 30)}`)
}

/** What stands in a network's room in place of the box to write in, or null where the person can write. */
export function noPostWords(network: Network | null): string | null {
  if (network?.state === 'left') return `This computer left ${network.name}, so its rooms are read only here.`
  if (network?.state === 'removed') return `This computer was removed from ${network.name}, so its rooms are read only here.`
  if (network?.state === 'member') return null
  return "Radio doesn't list this room's network, so the room is read only here."
}

/** How far to trust what a room holds: its own scope, or the linked network's when that is trusted less. One Radio has no mark of is trusted least. */
export function roomScope(room: { scope: string; sharedWith?: string }, networks: Network[]): string {
  if (room.sharedWith === undefined) return room.scope
  const other = networks.find(item => item.id === room.sharedWith)?.scope ?? 'unknown'
  return rank(other) > rank(room.scope) ? other : room.scope
}
