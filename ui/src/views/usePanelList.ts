import { computed, onMounted, onUnmounted, ref } from 'vue'
import { groupRooms, local, type Network } from '../networks'
import { readListed, readPanel, roomKey, type PanelState, type Room } from '../rooms'
import { panelOpen } from '../panels'
import { RadioError, type RadioTransport } from '../transport'
import { inTurn, tasksEach } from './useRooms'

export function usePanelList(transport: RadioTransport) {
  const rooms = ref<Room[]>([])
  const networks = ref<Network[]>([])
  /** Why the networks' rooms can't be read, or null when they can. */
  const networksError = ref<string | null>(null)
  /** Whether a network has more rooms than the list takes. */
  const more = ref(false)
  const asked = new Map<string, number>()
  const panels = ref(new Map<string, PanelState | null>())
  const panelSeq = new Map<string, number>()
  const loading = ref(true)
  const error = ref<RadioError | null>(null)
  const now = ref(Date.now() / 1000)
  let stopped = false
  let generation = 0
  let timer: ReturnType<typeof setTimeout> | undefined
  const listed = computed(() => rooms.value.flatMap(room => {
    const key = roomKey(room)
    const panel = panels.value.get(key)
    return panel ? [{ ...room, key, panel }] : []
  }).sort((a, b) => b.created - a.created || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0)))
  async function cycle(): Promise<void> {
    const version = ++generation
    const current = () => !stopped && version === generation
    try {
      const read = await readListed(transport)
      if (!current()) return
      if (read.networks) networks.value = read.networks
      networksError.value = read.failed
      more.value = read.more
      const list = groupRooms(read.failed === null ? read.rooms : [...read.rooms, ...rooms.value.filter(room => room.network !== local)], networks.value).flatMap(group => group.rooms)
      rooms.value = list
      const ids = new Set(list.map(roomKey))
      for (const id of panels.value.keys()) if (!ids.has(id)) { panels.value.delete(id); panelSeq.delete(id) }
      for (const id of asked.keys()) if (!ids.has(id)) asked.delete(id)
      const pending = inTurn(list, asked).filter(room => {
        const panel = panels.value.get(roomKey(room))
        return panel !== null && (panel === undefined || panelOpen(panel) || panelSeq.get(roomKey(room)) !== room.lastSeq)
      }).slice(0, tasksEach)
      let index = 0
      await Promise.all(Array.from({ length: Math.min(4, pending.length) }, async () => {
        while (index < pending.length && current()) {
          const room = pending[index++]!
          const key = roomKey(room)
          asked.set(key, version)
          try {
            const panel = await readPanel(transport, room.id, room.network)
            if (current()) { panels.value.set(key, panel); panelSeq.set(key, room.lastSeq) }
          } catch { if (current()) panelSeq.delete(key) }
        }
      }))
      if (current()) error.value = null
    } catch (reason) { if (current()) error.value = reason as RadioError }
    finally {
      if (current()) { loading.value = false; now.value = Date.now() / 1000; timer = setTimeout(cycle, 5000) }
    }
  }
  onMounted(cycle)
  onUnmounted(() => { stopped = true; generation++; clearTimeout(timer) })
  return { listed, networks, networksError, more, loading, error, now }
}
