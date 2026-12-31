import { ref, watch } from 'vue'
import { apart, type Network } from '../networks'
import { askMark, reads, standingWords, type Mark, type MarkKind } from '../standing'
import type { RadioTransport } from '../transport'

/** What was asked of one mark. `asked` stays until the network reads so, since Radio tells no app of a Cancel. */
export interface MarkState { busy: boolean; asked: Mark | null; /** Whether the network can come to read so: it didn't when this was asked. */ shows: boolean; /** Whether it does once the person says yes. */ tells: boolean; error: string | null }
export type Marks = ReturnType<typeof useMarks>
const untouched: Readonly<MarkState> = { busy: false, asked: null, shows: false, tells: false, error: null }

/** The marks the person asked Radio to change, of every network, for as long as the view is open. */
export function useMarks(transport: RadioTransport, networks: () => Network[]) {
  const states = ref(new Map<string, MarkState>())
  const key = (network: string, kind: MarkKind) => `${kind} ${network}`
  function of(network: string, kind: MarkKind): Readonly<MarkState> { return states.value.get(key(network, kind)) ?? untouched }
  async function ask(network: Network, label: string, mark: Mark): Promise<void> {
    const at = key(network.id, mark.kind)
    const before = of(network.id, mark.kind)
    if (before.busy) return
    states.value.set(at, { ...before, busy: true, error: null })
    const shows = !reads(network, mark)
    // Of working together Radio says only when everyone's is on, so a yes to this computer's part may show nowhere.
    const tells = shows && !(mark.kind === 'together' && mark.on)
    try {
      await askMark(transport, network.id, mark)
      states.value.set(at, { busy: false, asked: mark, shows, tells, error: null })
      settle()
    } catch (reason) { states.value.set(at, { ...of(network.id, mark.kind), busy: false, error: standingWords(reason, apart(label)) }) }
  }
  function close(network: string, kind: MarkKind): void { states.value.set(key(network, kind), { ...untouched, busy: of(network, kind).busy }) }
  function settle(): void {
    for (const network of networks()) for (const kind of ['scope', 'direct', 'together'] as const) {
      const { asked, shows } = of(network.id, kind)
      if (asked && (network.state !== 'member' || (shows && reads(network, asked)))) close(network.id, kind)
    }
  }
  /** The ports that wait for the person's yes. */
  function ports(): number[] { return [...states.value.values()].flatMap(({ asked }) => asked?.kind === 'direct' && asked.port !== null ? [asked.port] : []) }
  watch(networks, settle)
  return { of, ask, close, ports }
}
