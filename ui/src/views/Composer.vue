<script setup lang="ts">
import { computed, useId } from 'vue'
import { IconSend } from '@tabler/icons-vue'
import { usePost } from './usePost'
import AskedNote from './AskedNote.vue'
import PostAs from './PostAs.vue'
import { shared, type Network } from '../networks'
import type { Asked, Posting, Sent } from '../posting'
import type { Participant } from '../quotes'
import type { Room } from '../rooms'
import { radioTransport } from '../transport'
import { useRadioWords } from '../words'
const props = defineProps<{ room: Room; networks: Network[]; own?: Participant; asked?: Asked; posting: Posting; modelValue: string; onSent: (event: Sent) => void }>()
const emit = defineEmits<{ 'update:modelValue': [value: string] }>()
const transport = radioTransport.useBackend()
const words = useRadioWords()
const id = useId()
const text = computed({ get: () => props.modelValue, set: value => emit('update:modelValue', value) })
const { sending, error, tooLong, disabled, send, keydown } = usePost(transport, () => props.room, () => props.networks, () => words.person, text, event => props.onSent(event), props.posting)
</script>

<template>
  <div class="card-footer">
    <label class="form-label" :for="id">Write to the room</label>
    <div class="input-group">
      <textarea :id="id" v-model="text" :readonly="sending" class="form-control" rows="2" placeholder="Everyone in the room sees this" @keydown="keydown" />
      <button class="btn btn-primary" type="button" :disabled="disabled" @click="send"><IconSend class="icon me-1" />Send</button>
    </div>
    <div v-if="tooLong" class="form-hint text-danger">A message can be at most 4 KB.</div>
    <div v-else class="form-hint text-break"><PostAs :room="room" :networks="networks" :own="own" /><template v-if="!shared(room.scope)">{{ ' ' }}Each assistant reads it before its next reply.</template></div>
    <AskedNote v-if="asked?.body === text && !asked.gaveUp">Nothing is sent until you choose Post there, and your words stay here while this view is open. If Radio no longer asks and they aren't in the room, send them again.</AskedNote>
    <div v-if="error" class="invalid-feedback d-block text-break">{{ error }}</div>
  </div>
</template>
