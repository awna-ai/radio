import { computed, onMounted, onUnmounted, ref } from 'vue'
import { readPanel, readRooms, type PanelState, type Room } from '../rooms'
import { panelOpen } from '../panels'
import { RadioError, type RadioTransport } from '../transport'

export function usePanelList(transport: RadioTransport) {
  const rooms = ref<Room[]>([])
  const panels = ref(new Map<string, PanelState | null>())
  const panelSeq = new Map<string, number>()
  const loading = ref(true)
  const error = ref<RadioError | null>(null)
  const now = ref(Date.now() / 1000)
  let stopped = false
  let generation = 0
  let timer: ReturnType<typeof setTimeout> | undefined
  const listed = computed(() => rooms.value.flatMap(room => {
    const panel = panels.value.get(room.id)
    return panel ? [{ ...room, panel }] : []
  }).sort((a, b) => b.created - a.created || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0)))
  async function cycle(): Promise<void> {
    const version = ++generation
    const current = () => !stopped && version === generation
    try {
      const list = await readRooms(transport)
      if (!current()) return
      rooms.value = list
      const ids = new Set(list.map(room => room.id))
      for (const id of panels.value.keys()) if (!ids.has(id)) { panels.value.delete(id); panelSeq.delete(id) }
      const pending = list.filter(room => {
        const panel = panels.value.get(room.id)
        return panel !== null && (panel === undefined || panelOpen(panel) || panelSeq.get(room.id) !== room.lastSeq)
      })
      let index = 0
      await Promise.all(Array.from({ length: Math.min(4, pending.length) }, async () => {
        while (index < pending.length && current()) {
          const room = pending[index++]!
          try {
            const panel = await readPanel(transport, room.id)
            if (current()) { panels.value.set(room.id, panel); panelSeq.set(room.id, room.lastSeq) }
          } catch { if (current()) panelSeq.delete(room.id) }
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
  return { listed, loading, error, now }
}
