<script setup lang="ts">
import type { UnwrapNestedRefs } from 'vue'
import { IconHandStop } from '@tabler/icons-vue'
import { local, type Network } from '../networks'
import type { Asked } from '../posting'
import type { Participant } from '../quotes'
import type { Room } from '../rooms'
import { useRadioWords } from '../words'
import AskedNote from './AskedNote.vue'
import PostAs from './PostAs.vue'
import type { usePost } from './usePost'
defineProps<{ /** Whether a seat can still take a turn. */ open: boolean; /** The sending of the text, which the view keeps with it. */ post: UnwrapNestedRefs<ReturnType<typeof usePost>>; asked: Asked | null; place: Pick<Room, 'network' | 'scope' | 'sharedWith'>; networks: Network[]; own?: Participant }>()
const words = useRadioWords()
const text = defineModel<string>('text', { required: true })
</script>

<template>
  <div class="card-footer">
    <label class="form-label" for="radio-interject">Interject</label>
    <div class="input-group">
      <textarea id="radio-interject" v-model="text" :readonly="post.sending" class="form-control" rows="2" placeholder="Add something every seat should know" @keydown="open && post.keydown($event)" />
      <button v-if="open" class="btn btn-primary" type="button" :disabled="post.disabled" @click="post.send"><IconHandStop class="icon me-1" />Interject</button>
    </div>
    <div v-if="post.tooLong" class="form-hint text-danger">A message can be at most 4 KB.</div>
    <div v-else-if="!open" class="form-hint">The {{ words.deliberation.toLowerCase() }} is over, so no seat reads this any more. Copy your words if you want to keep them, or clear them.</div>
    <div v-else class="form-hint text-break">{{ `The ${words.deliberation.toLowerCase()} keeps going. Your words reach each seat on its next turn.` }}<template v-if="place.network !== local">{{ ' ' }}<PostAs :room="place" :networks="networks" :own="own" /></template></div>
    <AskedNote v-if="asked?.body === text && !asked.gaveUp"><template v-if="open">Nothing is sent until you choose Post there, and your words stay here while this view is open. If Radio no longer asks and they aren't in the room, send them again.</template><template v-else>Choosing Post there still puts your words in the room.</template></AskedNote>
    <div v-if="post.error" class="invalid-feedback d-block text-break">{{ post.error }}</div>
  </div>
</template>
