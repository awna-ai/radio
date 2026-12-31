import { computed, onMounted, onUnmounted, ref } from 'vue'
import { readLinks, readNetworkList, readPeople, type LinkAsk, type Network, type NetworkLink, type Person } from '../networks'
import type { Participant } from '../quotes'
import { RadioError, type RadioTransport } from '../transport'
import { useLinking } from './useLinking'

/** Polls between two reads of who is in a network, and of what it links with: once a minute. */
const detailsEach = 12

/** What Radio says of one network besides its row. Each half keeps its last answer when it can't be read again. */
export interface NetworkDetail { people?: Person[]; more: boolean; peopleError: string | null; links?: NetworkLink[]; /** The asks to link that wait. */ asks?: LinkAsk[]; linksError: string | null }
type Half = 'people' | 'links'

export function useNetworks(transport: RadioTransport, changed: () => void) {
  /** Null until Radio has listed them. */
  const networks = ref<Network[] | null>(null)
  const sharedComputer = ref(false)
  const error = ref<RadioError | null>(null)
  const details = ref(new Map<string, NetworkDetail>())
  /** The id of the network shown, or null for the person's computers. */
  const selected = ref<string | null>(null)
  /** When to read each half of a network again, by the count of polls, and how often in a row it couldn't be. One not here is read next. */
  const next = { people: new Map<string, { at: number; failed: number }>(), links: new Map<string, { at: number; failed: number }>() }
  const reading = new Set<string>()
  /** The networks whose links changed while they were being read, so the answer on its way is an old one. */
  const stale = new Set<string>()
  /** Each network with its scope and state. Whether a link counts goes by the scopes of both networks, so one change can change another network's links. */
  let marks = ''
  /** How often they changed. */
  let changes = 0
  let polls = 0
  let stopped = false
  let polling = false
  /** Whether to read the list again as soon as this read of it ends. */
  let soon = false
  let timer: ReturnType<typeof setTimeout> | undefined

  /** The personal network the person's computers are in. A shared computer's later ones, each direct on a port of its own, answer no other question. */
  const personal = computed(() => networks.value?.find(network => network.scope === 'personal' && !network.direct) ?? null)
  const others = computed(() => networks.value?.filter(network => network !== personal.value) ?? [])
  const shown = computed(() => others.value.find(network => network.id === selected.value) ?? null)

  /** The halves of a network to read now. The personal network's computers go by their own names, in the list of the person's computers. */
  function due(network: Network): Half[] {
    if (network.state !== 'member' || (network.scope === 'personal' && network.id !== personal.value?.id)) return []
    return (network.scope === 'personal' ? ['links'] as const : ['people', 'links'] as const).filter(half => (next[half].get(network.id)?.at ?? 0) <= polls)
  }
  async function read(network: Network): Promise<void> {
    if (reading.has(network.id)) return
    reading.add(network.id)
    for (const half of due(network)) {
      const from = changes
      const failed = next[half].get(network.id)?.failed ?? 0
      let answer: Partial<NetworkDetail>
      let again = { at: detailsEach, failed: 0 }
      try {
        answer = half === 'people' ? { ...await readPeople(transport, network.id), peopleError: null } : { ...await readLinks(transport, network.id), linksError: null }
      } catch (reason) {
        const { message } = reason as RadioError
        answer = half === 'people' ? { peopleError: message } : { linksError: message }
        // Soon at first, since Radio may only have been busy.
        again = { at: Math.min(2 ** failed, detailsEach), failed: failed + 1 }
      }
      // An answer from before a scope or a state changed may be wrong by now.
      if (stopped || changes !== from || stale.has(network.id)) break
      next[half].set(network.id, { ...again, at: polls + again.at })
      details.value.set(network.id, { ...(details.value.get(network.id) ?? { more: false, peopleError: null, linksError: null }), ...answer })
    }
    reading.delete(network.id)
    if (stale.delete(network.id) && !stopped) void read(network)
  }
  /** Reads a network's links again at once, after the person changed them. */
  function readLinksAgain(id: string): void {
    const network = networks.value?.find(item => item.id === id)
    if (!network) return
    next.links.delete(id)
    if (reading.has(id)) stale.add(id)
    else void read(network)
  }
  const linking = useLinking(transport, details, readLinksAgain)
  /** One network after another, the one the person looks at first. The next poll goes on with the others while one is slow. */
  async function readDue(): Promise<void> {
    while (!stopped && !error.value) {
      const waiting = (networks.value ?? []).filter(network => !reading.has(network.id) && due(network).length > 0)
      const first = waiting.find(network => network.id === selected.value) ?? waiting[0]
      if (!first) break
      await read(first)
    }
  }
  async function poll(): Promise<void> {
    if (polling) { soon = true; return }
    clearTimeout(timer)
    polling = true
    polls++
    try {
      const list = await readNetworkList(transport)
      if (stopped) return
      networks.value = list.networks
      sharedComputer.value = list.sharedComputer
      error.value = null
      // One that is gone doesn't take the screen when it comes back.
      if (!shown.value) selected.value = null
      const now = JSON.stringify(list.networks.map(({ id, scope, state }) => [id, scope, state]))
      if (now !== marks) {
        marks = now
        changes++
        next.people.clear(); next.links.clear()
        for (const [id, detail] of details.value) {
          if (list.networks.some(network => network.id === id)) details.value.set(id, { ...detail, links: undefined, asks: undefined })
          else details.value.delete(id)
        }
        if (changes > 1) changed()
      }
      // What the person says in Radio's own alert shows here soon.
      for (const id of linking.waiting()) next.links.delete(id)
      // Not while the list can't be read: every network would fail too, and then wait longer than the list does.
      void readDue()
    } catch (reason) { if (!stopped) error.value = reason as RadioError }
    finally {
      polling = false
      if (!stopped) timer = setTimeout(poll, soon ? 0 : 5000)
      soon = false
    }
  }
  function select(id: string | null): void {
    if (id === selected.value) return
    selected.value = id
    if (!shown.value) return
    next.people.delete(shown.value.id); next.links.delete(shown.value.id)
    // At once, whatever else is being read.
    void read(shown.value)
  }
  /** This computer took another name in a network, or may have (null). That can change others' marks too, so its people are read again, and an answer from before is dropped. */
  function named(id: string, participant: Participant | null): void {
    const detail = details.value.get(id)
    if (detail?.people && participant) details.value.set(id, { ...detail, people: detail.people.map(person => person.own ? { ...person, participant } : person) })
    changes++
    next.people.delete(id)
    const network = networks.value?.find(item => item.id === id)
    if (network) void read(network)
  }
  onMounted(poll)
  onUnmounted(() => { stopped = true; clearTimeout(timer) })
  return { networks, personal, others, shown, sharedComputer, error, details, select, named, refresh: poll, linking }
}
