import { computed, ref, watch, type Ref } from 'vue'
import { postAsPerson } from '../rooms'
import { RadioError, type RadioTransport } from '../transport'

export function usePost(transport: RadioTransport, room: () => string, person: () => string, text: Ref<string>, sent: (event: { room: string; body: string }) => void) {
  const sending = ref(false)
  const error = ref<string | null>(null)
  const tooLong = computed(() => new TextEncoder().encode(text.value).length > 4096)
  const disabled = computed(() => sending.value || !text.value.trim() || tooLong.value)
  watch(text, () => { error.value = null })
  async function send(): Promise<void> {
    if (disabled.value) return
    sending.value = true
    const body = text.value
    const id = room()
    try {
      await postAsPerson(transport, id, person(), body)
      sent({ room: id, body })
    } catch (reason) {
      error.value = reason instanceof RadioError && reason.kind === 'unreachable'
        ? "Radio isn't reachable, so nothing was sent."
        : reason instanceof RadioError && reason.kind === 'unreadable'
          ? "Radio's answer couldn't be read; check the room before sending again."
          : `Radio refused it: ${(reason as Error).message}`
    } finally { sending.value = false }
  }
  function keydown(event: KeyboardEvent): void {
    if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) { event.preventDefault(); void send() }
  }
  return { sending, error, tooLong, disabled, send, keydown }
}
