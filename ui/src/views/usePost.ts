import { computed, ref, watch, type Ref } from 'vue'
import { apart, networkLabel, type Network } from '../networks'
import { postAsPerson, roomKey, type RoomAt } from '../rooms'
import type { Sent } from '../posting'
import { refusalWords } from '../refusals'
import { RadioError, type RadioTransport } from '../transport'

export function usePost(transport: RadioTransport, room: () => RoomAt, networks: () => Network[], person: () => string, text: Ref<string>, sent: (event: Sent) => void) {
  const sending = ref(false)
  const error = ref<string | null>(null)
  const tooLong = computed(() => new TextEncoder().encode(text.value).length > 4096)
  const disabled = computed(() => sending.value || !text.value.trim() || tooLong.value)
  watch(text, () => { error.value = null })
  async function send(): Promise<void> {
    if (disabled.value) return
    sending.value = true
    error.value = null
    const body = text.value
    const { id, network } = room()
    const at = Math.floor(Date.now() / 1000)
    try {
      const outcome = await postAsPerson(transport, { id, network }, person(), body)
      sent({ room: roomKey({ id, network }), body, at, outcome })
    } catch (reason) {
      error.value = reason instanceof RadioError && reason.kind === 'unreachable'
        ? "Radio isn't reachable, so nothing was sent."
        : reason instanceof RadioError && reason.kind === 'unreadable'
          ? "Radio's answer couldn't be read; check the room before sending again."
          : refusalWords((reason as Error).message, apart(networkLabel(network, networks())))
    } finally { sending.value = false }
  }
  function keydown(event: KeyboardEvent): void {
    if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) { event.preventDefault(); void send() }
  }
  return { sending, error, tooLong, disabled, send, keydown }
}
