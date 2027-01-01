import { readParticipant, type Participant } from './quotes'
import { callRadio, RadioError, unreadableMessage, type RadioTransport } from './transport'

/** A network this computer is in, or was. */
export interface Network { id: string; name: string; scope: string; state: string; worksTogether: boolean; direct: boolean; /** The port of its direct connections, while they are allowed. */ port?: number; full: boolean; /** Whether this computer lets others in. Missing where Radio doesn't say, which is no no. */ admits?: boolean }
/** The rooms of one network, or this computer's own. */
export interface RoomGroup<T> { id: string; label: string; scope: string; network: Network | null; rooms: T[] }

export const local = 'local'

/** Whether a room holds other people's words, which a moderator can hide and a key goes with. */
export function shared(scope: string): boolean { return scope !== local && scope !== 'personal' }

/** The networks this computer is in or was, and whether it is a shared computer, one with nobody at it. */
export async function readNetworkList(transport: RadioTransport): Promise<{ networks: Network[]; sharedComputer: boolean }> {
  const { networks, shared } = await callRadio(transport, 'network_list')
  const unreadable = () => new RadioError('network_list', 'unreadable', unreadableMessage)
  if (!Array.isArray(networks)) throw unreadable()
  return { sharedComputer: shared === true, networks: networks.map((entry): Network => {
    if (entry === null || typeof entry !== 'object' || [entry.id, entry.name, entry.scope, entry.state].some(value => typeof value !== 'string')
      || typeof entry.work_together !== 'boolean') throw unreadable()
    return { id: entry.id, name: entry.name, scope: entry.scope, state: entry.state, worksTogether: entry.work_together,
      direct: entry.direct_port !== undefined && entry.direct_port !== null, ...(typeof entry.direct_port === 'number' ? { port: entry.direct_port } : {}), full: entry.rooms_full === true, ...(typeof entry.admits === 'boolean' ? { admits: entry.admits } : {}) }
  }) }
}
export async function readNetworks(transport: RadioTransport): Promise<Network[]> { return (await readNetworkList(transport)).networks }

/** What to call a network. Two of one name also show how their ids start, and so does one Radio no longer lists. */
export function networkLabel(id: string, networks: Network[]): string {
  const network = networks.find(item => item.id === id)
  if (!network) return `Network ${id.slice(0, 8)}`
  // A shared computer's later personal networks, each direct on a port of its own, are other people's.
  if (network.scope === 'personal' && !network.direct) return 'Your computers'
  return networks.some(item => item.name === network.name && item.id !== id) ? `${network.name} (${id.slice(0, 8)})` : network.name
}

/** A name somebody else chose, for a sentence or a list entry that holds no element to keep it apart from the words around it. */
export function apart(text: string): string { return `\u2068${text}\u2069` }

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

/** Pages of a network's computers read at most, so a very large network can't keep the screen busy. */
const peoplePages = 10
const peopleEach = 1000
/** The most computers of a network this screen reads. */
export const peopleMost = peoplePages * peopleEach
/** The computers of an internal or external network, a page at a time. The last page read says whether there are more. */
async function* participantPages(transport: RadioTransport, network: string): AsyncGenerator<{ list: any[]; more: boolean }> {
  const op = 'network_participant_list'
  const unreadable = () => new RadioError(op, 'unreadable', unreadableMessage)
  let after: string | undefined
  for (let page = 0; page < peoplePages; page++) {
    const { network_participants: list } = await callRadio(transport, 'network_participant_list', { network, limit: peopleEach, ...(after === undefined ? {} : { after }) })
    if (!Array.isArray(list)) throw unreadable()
    yield { list, more: list.length >= peopleEach }
    if (list.length < peopleEach) return
    after = list[list.length - 1]?.computer
    if (typeof after !== 'string') throw unreadable()
  }
}
/** How many computers a network has, as far as this screen reads. */
export function countWords(count: number, more = false): string { return more ? `${count.toLocaleString('en')} or more computers` : `${count} ${count === 1 ? 'computer' : 'computers'}` }
/** Who this computer is in an internal or external network, or null where that isn't found. */
export async function readOwn(transport: RadioTransport, network: string): Promise<Participant | null> {
  for await (const { list } of participantPages(transport, network)) {
    const own = list.find(entry => entry?.own === true)
    if (own) return readParticipant(own.participant)
  }
  return null
}

/** One computer of an internal or external network, by its key there. Its name is its own word. */
export interface Person { key: string; own: boolean; participant: Participant; /** This computer vouches for the name. */ vouchedHere?: true }
/** The computers of an internal or external network, this one first, and whether there are more than the screen reads. */
export async function readPeople(transport: RadioTransport, network: string): Promise<{ people: Person[]; more: boolean }> {
  const people = new Map<string, Person & { vouchedBy?: string }>()
  let more = false
  for await (const page of participantPages(transport, network)) {
    more = page.more
    for (const entry of page.list) {
      const participant = readParticipant(entry?.participant)
      if (participant === null || typeof entry.computer !== 'string') throw new RadioError('network_participant_list', 'unreadable', unreadableMessage)
      people.set(entry.computer, { key: entry.computer, own: entry.own === true, participant, vouchedBy: entry.participant.vouched_by })
    }
  }
  const own = [...people.values()].find(person => person.own)?.key
  const read = [...people.values()].map(({ vouchedBy, ...person }): Person => ({ ...person, ...(own !== undefined && vouchedBy === own ? { vouchedHere: true as const } : {}) }))
  return { people: read.sort((a, b) => Number(b.own) - Number(a.own)), more }
}

/** A network that one of the person's networks links with. All but `counts` and `whyNot` is what the other one's founder signed. */
export interface NetworkLink { entry: string; network?: string; name?: string; founder?: string; agreed: boolean; counts: boolean; whyNot?: string }
/** An ask to link that waits: `own` for one this computer made, else one that waits for its answer. `network`, `name` and `founder` are the other network's. */
export interface LinkAsk { own: boolean; network: string; name?: string; founder?: string; computer: string; /** What the asking network's founder signed. */ entry: string; /** The same of the asked one. */ to: string; delivered?: boolean; whyNot?: string }
export async function readLinks(transport: RadioTransport, network: string): Promise<{ links: NetworkLink[]; asks: LinkAsk[] }> {
  const { network_links: links, network_link_asks: asks } = await callRadio(transport, 'network_link_list', { network })
  const unreadable = () => new RadioError('network_link_list', 'unreadable', unreadableMessage)
  if (!Array.isArray(links) || !Array.isArray(asks)) throw unreadable()
  return { links: links.map((entry): NetworkLink => {
    if (entry === null || typeof entry !== 'object' || typeof entry.entry !== 'string' || typeof entry.agreed !== 'boolean' || typeof entry.counts !== 'boolean'
      || [entry.network, entry.name, entry.founder, entry.why_not].some(value => value !== undefined && typeof value !== 'string')) throw unreadable()
    return { entry: entry.entry, network: entry.network, name: entry.name, founder: entry.founder, agreed: entry.agreed, counts: entry.counts, whyNot: entry.why_not }
  }), asks: asks.map((ask): LinkAsk => {
    if (ask === null || typeof ask !== 'object' || typeof ask.own !== 'boolean' || [ask.network, ask.computer, ask.entry, ask.to].some(value => typeof value !== 'string')
      || [ask.name, ask.founder, ask.why_not].some(value => value !== undefined && typeof value !== 'string') || (ask.delivered !== undefined && typeof ask.delivered !== 'boolean')) throw unreadable()
    return { own: ask.own, network: ask.network, name: ask.name, founder: ask.founder, computer: ask.computer, entry: ask.entry, to: ask.to, delivered: ask.delivered, whyNot: ask.why_not }
  }) }
}

const linkReasons = new Map([
  ['no_mark', "doesn't count here: Radio doesn't know how you treat one of the two"],
  ['other_scope', "doesn't count here: you treat one as internal and the other as external"],
  ['shared', "doesn't count here: a shared computer never links networks"],
])
/** Why a link doesn't count, in place of Radio's word for it. */
export function linkWords(link: { agreed?: boolean; whyNot?: string }): string {
  // A shared computer says `agreed: false` of a personal network's link that may well be agreed.
  if (link.agreed === false && link.whyNot !== 'shared') return "doesn't count: the two founders haven't both agreed"
  return linkReasons.get(link.whyNot ?? '') ?? "doesn't count here"
}

/** Whether this computer opened a room of an internal or external network. A computer's name there is made from its key, whose start `own` has. */
export function openedHere(room: { home: string }, own: Participant | undefined): boolean {
  return own !== undefined && room.home.startsWith(`m-${own.fingerprint.slice(0, 30)}`)
}

/** What stands in a network's room in place of the box to write in, or null where the person can write. */
export function noPostWords(network: Network | null): string | null {
  if (network?.state === 'left') return `This computer left ${apart(network.name)}, so its rooms are read only here.`
  if (network?.state === 'removed') return `This computer was removed from ${apart(network.name)}, so its rooms are read only here.`
  if (network?.state === 'member') return null
  return "Radio doesn't list this room's network, so the room is read only here."
}

/** What stands in a shared room in place of the box to write in, once the link between its two networks doesn't count here. */
export function linkStoppedWords(room: { network: string; sharedWith?: string }, networks: Network[]): string {
  return `The link between ${apart(networkLabel(room.network, networks))} and ${apart(networkLabel(room.sharedWith ?? '', networks))} doesn't count on this computer now, so this room is read only here.`
}

/** How far to trust what a room holds: its own scope, or the linked network's when that is trusted less. One Radio has no mark of is trusted least. */
export function roomScope(room: { scope: string; sharedWith?: string }, networks: Network[]): string {
  if (room.sharedWith === undefined) return room.scope
  const other = networks.find(item => item.id === room.sharedWith)?.scope ?? 'unknown'
  return rank(other) > rank(room.scope) ? other : room.scope
}
