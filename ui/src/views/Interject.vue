<script setup lang="ts">
import { watch } from 'vue'
import { IconHandStop } from '@tabler/icons-vue'
import { local, type Network } from '../networks'
import { arrived, type Asked, type Here } from '../posting'
import type { Participant } from '../quotes'
import type { Message, OutboxEntry, Room } from '../rooms'
import { radioTransport } from '../transport'
import { useRadioWords } from '../words'
import AskedNote from './AskedNote.vue'
import PostAs from './PostAs.vue'
import { usePost } from './usePost'
const props = defineProps<{ /** Whether a seat can still take a turn. */ open: boolean; room: string; place: Pick<Room, 'network' | 'scope' | 'sharedWith'>; networks: Network[]; own?: Participant; here: Here; messages: Message[]; outbox: OutboxEntry[]; onSent: () => unknown }>()
const words = useRadioWords()
// Kept by the view, so the person's words outlive a read that fails and the last turn.
const text = defineModel<string>('text', { required: true })
const asked = defineModel<Asked | null>('asked', { required: true })
function written(body: string): void {
  asked.value = null
  if (text.value === body) text.value = ''
}
const { sending, error, tooLong, disabled, send, keydown } = usePost(radioTransport.useBackend(), () => ({ id: props.room, network: props.place.network }), () => props.networks, () => words.person, text, event => {
  if (event.outcome === 'asked') asked.value = event
  else written(event.body)
  props.onSent()
})
watch(() => [props.messages, props.outbox] as const, ([messages, outbox]) => { if (asked.value && arrived(asked.value, { messages, outbox }, props.here)) written(asked.value.body) })
</script>

<template>
  <div class="card-footer">
    <label class="form-label" for="radio-interject">Interject</label>
    <div class="input-group">
      <textarea id="radio-interject" v-model="text" :readonly="sending" class="form-control" rows="2" placeholder="Add something every seat should know" @keydown="open && keydown($event)" />
      <button v-if="open" class="btn btn-primary" type="button" :disabled="disabled" @click="send"><IconHandStop class="icon me-1" />Interject</button>
    </div>
    <div v-if="tooLong" class="form-hint text-danger">A message can be at most 4 KB.</div>
    <div v-else-if="!open" class="form-hint">The {{ words.deliberation.toLowerCase() }} is over, so no seat reads this any more. Copy your words if you want to keep them, or clear them.</div>
    <div v-else class="form-hint text-break">{{ `The ${words.deliberation.toLowerCase()} keeps going. Your words reach each seat on its next turn.` }}<template v-if="place.network !== local">{{ ' ' }}<PostAs :room="place" :networks="networks" :own="own" /></template></div>
    <AskedNote v-if="asked?.body === text"><template v-if="open">Nothing is sent until you choose Post there, and your words stay here while this view is open. If Radio no longer asks and they aren't in the room, send them again.</template><template v-else>Choosing Post there still puts your words in the room.</template></AskedNote>
    <div v-if="error" class="invalid-feedback d-block text-break">{{ error }}</div>
  </div>
</template>
