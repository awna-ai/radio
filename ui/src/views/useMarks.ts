import { ref, watch } from 'vue'
import { apart, type Network } from '../networks'
import { askMark, changes, reads, standingWords, type Mark, type MarkKind } from '../standing'
import type { RadioError, RadioTransport } from '../transport'

/** What was asked of one mark. `asked` stays until the network reads so, since Radio tells no app of a Cancel. */
export interface MarkState { busy: boolean; asked: Mark | null; /** Whether the network can come to read so: it didn't when this was asked. */ shows: boolean; /** Whether it does once the person says yes. */ tells: boolean; error: string | null }
export type Marks = ReturnType<typeof useMarks>
const untouched: Readonly<MarkState> = { busy: false, asked: null, shows: false, tells: false, error: null }

/** What the person asked Radio to change, of every network, for as long as the view is open. `name` is the one this computer has in a network. */
export function useMarks(transport: RadioTransport, networks: () => Network[], name: (network: string) => string | undefined) {
  const states = ref(new Map<string, MarkState>())
  /** The port each network was last asked for, until its note goes or Radio refuses it. */
  const ports = new Map<string, number>()
  const key = (network: string, kind: MarkKind) => `${kind} ${network}`
  function of(network: string, kind: MarkKind): Readonly<MarkState> { return states.value.get(key(network, kind)) ?? untouched }
  /** Answers whether Radio asks the person now. */
  async function ask(network: Network, label: string, mark: Mark): Promise<boolean> {
    const at = key(network.id, mark.kind)
    const before = of(network.id, mark.kind)
    if (before.busy) return false
    states.value.set(at, { ...before, busy: true, error: null })
    const waits = ports.has(network.id)
    if (mark.kind === 'direct' && mark.port !== null) ports.set(network.id, mark.port)
    const shows = !reads(network, mark, name(network.id))
    // Of working together Radio says only when everyone's is on, so a yes to this computer's part may show nowhere.
    const tells = shows && !(mark.kind === 'together' && mark.on)
    try {
      await askMark(transport, network.id, mark)
      states.value.set(at, { busy: false, asked: mark, shows, tells, error: null })
      settle()
      return true
    } catch (reason) {
      states.value.set(at, { ...of(network.id, mark.kind), busy: false, error: standingWords(reason, apart(label)) })
      // An ask that Radio didn't answer may wait all the same.
      if (!waits && mark.kind === 'direct' && (reason as RadioError).kind === 'refused') ports.delete(network.id)
      return false
    }
  }
  function close(network: string, kind: MarkKind): void {
    if (kind === 'direct') ports.delete(network)
    states.value.set(key(network, kind), { ...untouched, busy: of(network, kind).busy })
  }
  /** Puts away why the last ask failed, and nothing that still waits. */
  function forgive(network: string, kind: MarkKind): void { if (of(network, kind).error) states.value.set(key(network, kind), { ...of(network, kind), error: null }) }
  function settle(): void {
    const listed = networks()
    for (const [at, { asked, shows }] of states.value) {
      if (!asked) continue
      const id = at.slice(at.indexOf(' ') + 1)
      const network = listed.find(item => item.id === id)
      if (!network || !changes(network, asked.kind) || (shows && reads(network, asked, name(id)))) close(id, asked.kind)
    }
  }
  /** The ports that other networks than this one may wait for the person's yes with. */
  function portsBut(network: string): number[] { return [...ports].filter(([id]) => id !== network).map(([, port]) => port) }
  watch([networks, () => networks().map(network => name(network.id)).join('\n')], settle)
  return { of, ask, close, forgive, portsBut }
}
