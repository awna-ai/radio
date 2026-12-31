import { ref, watch, type Ref } from 'vue'
import { readLinks } from '../networks'
import type { Room } from '../rooms'
import type { RadioTransport } from '../transport'

/** Polls between two reads of whether a link still counts: once a minute. */
const readEach = 12

/** Whether the link between the two networks of a shared room counts here, or null for any other room and while Radio hasn't said. `now` moves once a poll. */
export function useSharedLink(transport: RadioTransport, room: () => Pick<Room, 'network' | 'sharedWith'> | null, now: Ref<number>): Ref<boolean | null> {
  const counts = ref<boolean | null>(null)
  let polls = 0
  let generation = 0
  async function read(): Promise<void> {
    const at = room()
    const mine = ++generation
    if (at?.sharedWith === undefined) return
    try {
      const { links } = await readLinks(transport, at.network)
      if (mine === generation) counts.value = links.some(link => link.network === at.sharedWith && link.counts)
    } catch { /* The last answer stands. Radio refuses what it doesn't take. */ }
  }
  watch(() => [room()?.network, room()?.sharedWith].join(' '), () => { counts.value = null; polls = 0; void read() }, { immediate: true })
  watch(now, () => { if (++polls % readEach === 0) void read() })
  return counts
}
