import { ref } from 'vue'
import type { Here } from '../posting'
import { readOwn, shared, type Network } from '../networks'
import type { Participant } from '../quotes'
import type { Room } from '../rooms'
import type { RadioTransport } from '../transport'

/** Who this computer is in each network whose room was opened. One Radio doesn't tell is not in it. */
export function useOwn(transport: RadioTransport) {
  const own = ref(new Map<string, Participant>())
  const asking = new Map<string, Promise<void>>()
  /** Networks Radio answered for when last asked, whether or not it found this computer. */
  const answered = new Set<string>()
  /** Asked again each time a room is opened, since the person can take another name. The personal network has no such names. */
  function learnOwn(room: Pick<Room, 'network' | 'scope'>, networks: Network[]): Promise<void> {
    const network = networks.find(item => item.id === room.network)
    if (!shared(room.scope) || network?.state !== 'member' || network.scope === 'personal') return Promise.resolve()
    const running = asking.get(room.network) ?? ask(room.network).finally(() => asking.delete(room.network))
    asking.set(room.network, running)
    return running
  }
  async function ask(network: string): Promise<void> {
    try {
      const read = await readOwn(transport, network)
      if (read === null) own.value.delete(network)
      else own.value.set(network, read)
      answered.add(network)
    } catch { answered.delete(network) /* The screen then keeps the name it had, or names the network alone. */ }
  }
  /** Asks where Radio hasn't answered yet: it failed to, or the networks couldn't be read. */
  function retryOwn(room: Pick<Room, 'network' | 'scope'>, networks: Network[]): Promise<void> { return answered.has(room.network) ? Promise.resolve() : learnOwn(room, networks) }
  function here(network: string, networks: Network[]): Here {
    return { network, personal: networks.find(item => item.id === network)?.scope === 'personal', own: own.value.get(network) }
  }
  return { own, learnOwn, retryOwn, here }
}
