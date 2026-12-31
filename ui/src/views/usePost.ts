import { computed, reactive, ref, watch, type Ref } from 'vue'
import { apart, networkLabel, type Network } from '../networks'
import { postAsPerson, roomKey, type RoomAt } from '../rooms'
import type { Posting, Sent } from '../posting'
import { refusalWords } from '../refusals'
import { RadioError, type RadioTransport } from '../transport'

export function usePost(transport: RadioTransport, room: () => RoomAt, networks: () => Network[], person: () => string, text: Ref<string>, sent: (event: Sent) => void, posting: Posting = reactive({ onWay: [], refused: [] })) {
  const sending = ref(false)
  const error = computed(() => {
    const own = posting.refused.find(item => item.body === text.value)
    const last = posting.refused.at(-1)
    return own?.words ?? (last ? `About what you sent before: ${last.words}` : null)
  })
  const tooLong = computed(() => new TextEncoder().encode(text.value).length > 4096)
  const disabled = computed(() => posting.onWay.includes(text.value) || !text.value.trim() || tooLong.value)
  watch(text, (_, before) => { posting.refused = posting.refused.filter(item => item.body !== before) })
  async function send(): Promise<void> {
    if (disabled.value) return
    sending.value = true
    const body = text.value
    posting.refused = []
    posting.onWay.push(body)
    const { id, network } = room()
    const at = Math.floor(Date.now() / 1000)
    try {
      const outcome = await postAsPerson(transport, { id, network }, person(), body)
      sent({ room: roomKey({ id, network }), body, at, outcome })
    } catch (reason) {
      const words = reason instanceof RadioError && reason.kind === 'unreachable'
        ? "Radio isn't reachable, so nothing was sent."
        : reason instanceof RadioError && reason.kind === 'unreadable'
          ? "Radio's answer couldn't be read; check the room before sending again."
          : refusalWords((reason as Error).message, apart(networkLabel(network, networks())))
      posting.refused.push({ body, words })
    } finally {
      sending.value = false
      posting.onWay.splice(posting.onWay.indexOf(body), 1)
    }
  }
  function keydown(event: KeyboardEvent): void {
    if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) { event.preventDefault(); void send() }
  }
  return { sending, error, tooLong, disabled, send, keydown }
}
