import { ref } from 'vue'
import { readOwn, shared, type Network } from '../networks'
import type { Participant } from '../quotes'
import type { Room } from '../rooms'
import type { RadioTransport } from '../transport'

/** Who this computer is in each network whose room was opened. One Radio doesn't tell is not in it. */
export function useOwn(transport: RadioTransport) {
  const own = ref(new Map<string, Participant>())
  /** Asked again each time a room is opened, since the person can take another name. The personal network has no such names. */
  async function learnOwn(room: Pick<Room, 'network' | 'scope'>, networks: Network[]): Promise<void> {
    const network = networks.find(item => item.id === room.network)
    if (!shared(room.scope) || network?.state !== 'member' || network.scope === 'personal') return
    try {
      const read = await readOwn(transport, room.network)
      if (read === null) own.value.delete(room.network)
      else own.value.set(room.network, read)
    } catch { /* The screen then keeps the name it had, or names the network alone. */ }
  }
  return { own, learnOwn }
}
