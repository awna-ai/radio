export interface SeenStore {
  load(): Record<string, number> | null
  save(map: Record<string, number>): void
}
const key = 'radio-ui.seen.v1'

export function localSeenStore(storage?: Pick<Storage, 'getItem' | 'setItem'>): SeenStore {
  return {
    load() {
      try {
        const value: unknown = JSON.parse((storage ?? localStorage).getItem(key) ?? 'null')
        if (value === null || typeof value !== 'object' || Array.isArray(value)
          || !Object.values(value).every(seq => typeof seq === 'number' && Number.isInteger(seq) && seq >= 0)) return null
        return value as Record<string, number>
      } catch { return null }
    },
    save(map) {
      try { (storage ?? localStorage).setItem(key, JSON.stringify(map)) } catch { /* The in-memory map remains usable. */ }
    },
  }
}

type SeenRoom = { id: string; lastSeq: number }
export function createSeen(store: SeenStore) {
  let map = store.load()
  let rooms: SeenRoom[] = []
  function numberFor(id: string): number {
    return map !== null && Object.hasOwn(map, id) ? map[id]! : 0
  }
  function save() {
    const entries = rooms.slice(0, 1000).map(room => [room.id, numberFor(room.id)] as const)
    store.save(Object.fromEntries(entries))
  }
  return {
    update(list: SeenRoom[]) {
      rooms = list
      const firstRun = map === null
      map = Object.fromEntries(rooms.map(room => [room.id, firstRun ? room.lastSeq : numberFor(room.id)]))
      save()
    },
    mark(room: string, seq: number) {
      if (map === null) map = Object.create(null) as Record<string, number>
      map[room] = Math.max(numberFor(room), seq)
      save()
    },
    unread(room: SeenRoom) { return Math.max(0, room.lastSeq - (numberFor(room.id))) },
  }
}
