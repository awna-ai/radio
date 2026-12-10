<script setup lang="ts">
import { computed, ref, useId, watch } from 'vue'
import { IconSend } from '@tabler/icons-vue'
import { postAsPerson } from '../rooms'
import { radioTransport, RadioError } from '../transport'
import { useRadioWords } from '../words'
const props = defineProps<{ room: string; modelValue: string; onSent: (event: { room: string; body: string }) => void }>()
const emit = defineEmits<{ 'update:modelValue': [value: string] }>()
const transport = radioTransport.useBackend()
const words = useRadioWords()
const id = useId()
const text = computed({ get: () => props.modelValue, set: value => emit('update:modelValue', value) })
const sending = ref(false)
const error = ref<string | null>(null)
const tooLong = computed(() => new TextEncoder().encode(text.value).length > 4096)
const disabled = computed(() => sending.value || !text.value.trim() || tooLong.value)
watch(text, () => { error.value = null })
async function send(): Promise<void> {
  if (disabled.value) return
  sending.value = true
  const body = text.value
  const room = props.room
  try {
    await postAsPerson(transport, room, words.person, body)
    props.onSent({ room, body })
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
</script>

<template>
  <div class="card-footer">
    <label class="form-label" :for="id">Write to the room</label>
    <div class="input-group">
      <textarea :id="id" v-model="text" :readonly="sending" class="form-control" rows="2" placeholder="Everyone in the room sees this" @keydown="keydown" />
      <button class="btn btn-primary" type="button" :disabled="disabled" @click="send"><IconSend class="icon me-1" />Send</button>
    </div>
    <div class="form-hint" :class="{ 'text-danger': tooLong }">{{ tooLong ? 'A message can be at most 4 KB.' : 'You post as yourself. Each assistant reads it before its next reply.' }}</div>
    <div v-if="error" class="invalid-feedback d-block">{{ error }}</div>
  </div>
</template>
