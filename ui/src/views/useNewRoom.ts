import { computed, ref, watch } from 'vue'
import { apart, local, networkLabel, type Network } from '../networks'
import { refusalWords } from '../refusals'
import { isRoomId, roomIdFrom } from '../roomIds'
import { createRoom, roomKey } from '../rooms'
import { RadioError, type RadioTransport } from '../transport'

/** The New room form: what the person filled in, and what came of asking for the room. The view keeps it, since the form goes away while a read fails. */
export function useNewRoom(transport: RadioTransport, networks: () => Network[], opened: (room: string) => void) {
  /** Whether the form is open. */
  const creating = ref(false)
  /** Whether the person opened it just now, so its title takes the focus. A form that comes back after a failed read takes none: the person may be writing elsewhere. */
  const fresh = ref(false)
  const title = ref('')
  const id = ref('')
  const where = ref(local)
  /** Whether the person wrote the id themselves, so it no longer follows the title. */
  const edited = ref(false)
  const sending = ref(false)
  const error = ref<string | null>(null)
  /** The key of the room Radio asks the person about, or null. */
  const asked = ref<string | null>(null)
  /** Moves on when the form closes, so that a later answer about its room says nothing in the next one. */
  let form = 0
  const open = computed(() => networks().filter(network => network.state === 'member'))
  const network = computed(() => open.value.find(item => item.id === where.value) ?? null)
  const disabled = computed(() => sending.value || !title.value.trim() || !isRoomId(id.value) || (where.value !== local && network.value === null))
  watch(title, () => { if (!edited.value) id.value = roomIdFrom(title.value) })
  watch([title, id, where], () => { error.value = null; asked.value = null })
  function editId(event: Event): void {
    id.value = (event.target as HTMLInputElement).value
    edited.value = id.value !== ''
  }
  function start(): void {
    if (creating.value) return
    creating.value = true
    fresh.value = true
  }
  /** Empties the form too, and with the title goes what came of asking. */
  function close(): void {
    form++
    creating.value = false
    title.value = ''
    id.value = ''
    where.value = local
    edited.value = false
    sending.value = false
  }
  async function submit(): Promise<void> {
    if (disabled.value) return
    const mine = form
    sending.value = true
    error.value = null
    const at = { id: id.value, network: where.value }
    let outcome: 'opened' | 'asked' | null = null
    let refused: string | null = null
    try { outcome = await createRoom(transport, at, title.value) } catch (reason) {
      refused = reason instanceof RadioError && reason.kind === 'unreachable'
        ? "Radio isn't reachable, so the room wasn't opened."
        : reason instanceof RadioError && reason.kind === 'unreadable'
          ? "Radio's answer couldn't be read; check the room list before trying again."
          : refusalWords((reason as Error).message, apart(networkLabel(at.network, networks())))
    }
    if (mine !== form) return
    sending.value = false
    error.value = refused
    if (outcome === 'asked') asked.value = roomKey(at)
    else if (outcome === 'opened') {
      close()
      opened(roomKey(at))
    }
  }
  return { creating, fresh, title, id, where, sending, error, asked, open, network, disabled, editId, start, close, submit }
}
