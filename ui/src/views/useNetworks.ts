import { computed, onMounted, onUnmounted, ref } from 'vue'
import { readLinks, readNetworkList, readPeople, type Network, type NetworkLink, type Person } from '../networks'
import { RadioError, type RadioTransport } from '../transport'

/** Polls between two reads of who is in a network and what it links with: once a minute. */
const detailsEach = 12

/** What Radio says of one network besides its row. Each half keeps its last answer when it can't be read again. */
export interface NetworkDetail { people?: Person[]; more: boolean; peopleError: string | null; links?: NetworkLink[]; linksError: string | null }

export function useNetworks(transport: RadioTransport, changed: () => void) {
  /** Null until Radio has listed them. */
  const networks = ref<Network[] | null>(null)
  const sharedComputer = ref(false)
  const error = ref<RadioError | null>(null)
  const details = ref(new Map<string, NetworkDetail>())
  /** The id of the network shown, or null for the person's computers. */
  const selected = ref<string | null>(null)
  /** The poll that last read a network's details. */
  const readAt = new Map<string, number>()
  let polls = 0
  let running = false
  let rerun = false
  let stopped = false
  let timer: ReturnType<typeof setTimeout> | undefined

  /** The personal network the person's computers are in. A shared computer's later ones, each direct on a port of its own, answer no other question. */
  const personal = computed(() => networks.value?.find(network => network.scope === 'personal' && network.state === 'member' && !network.direct) ?? null)
  const others = computed(() => networks.value?.filter(network => network !== personal.value) ?? [])
  const shown = computed(() => others.value.find(network => network.id === selected.value) ?? null)

  async function readDetail(network: Network): Promise<void> {
    const detail: NetworkDetail = { ...(details.value.get(network.id) ?? { more: false }), peopleError: null, linksError: null }
    // The personal network's computers go by their own names, in the list of the person's computers.
    if (network.scope !== 'personal') {
      try { Object.assign(detail, await readPeople(transport, network.id)) } catch (reason) { detail.peopleError = (reason as RadioError).message }
    }
    if (stopped) return
    try { detail.links = await readLinks(transport, network.id) } catch (reason) { detail.linksError = (reason as RadioError).message }
    if (!stopped) details.value.set(network.id, detail)
  }
  async function cycle(): Promise<void> {
    if (stopped) return
    if (running) { rerun = true; return }
    clearTimeout(timer)
    running = true
    polls++
    try {
      const read = await readNetworkList(transport)
      if (stopped) return
      // Whether a link counts goes by how each of the two networks is marked, so a change to one row can change another's.
      if (JSON.stringify(read.networks) !== JSON.stringify(networks.value)) {
        readAt.clear()
        if (networks.value !== null) changed()
      }
      networks.value = read.networks
      sharedComputer.value = read.sharedComputer
      error.value = null
      const asked = read.networks.filter(network => network.state === 'member' && (network.scope !== 'personal' || network.id === personal.value?.id))
      for (const id of details.value.keys()) if (!asked.some(network => network.id === id)) details.value.delete(id)
      // The one the person looks at first, since the rest may take a while.
      asked.sort((a, b) => Number(b.id === selected.value) - Number(a.id === selected.value))
      for (const network of asked) {
        const last = readAt.get(network.id)
        if (last !== undefined && polls - last < detailsEach) continue
        readAt.set(network.id, polls)
        await readDetail(network)
        if (stopped) return
      }
    } catch (reason) { if (!stopped) error.value = reason as RadioError }
    finally {
      running = false
      if (!stopped) {
        timer = setTimeout(cycle, rerun ? 0 : 5000)
        rerun = false
      }
    }
  }
  function select(id: string | null): void {
    if (id === selected.value) return
    selected.value = id
    if (id === null) return
    readAt.delete(id)
    void cycle()
  }
  onMounted(cycle)
  onUnmounted(() => { stopped = true; clearTimeout(timer) })
  return { networks, personal, others, shown, sharedComputer, error, details, select }
}
