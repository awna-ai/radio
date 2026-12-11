<script setup lang="ts">
import { computed, useId } from 'vue'
import { IconSend } from '@tabler/icons-vue'
import { usePost } from './usePost'
import { radioTransport } from '../transport'
import { useRadioWords } from '../words'
const props = defineProps<{ room: string; modelValue: string; onSent: (event: { room: string; body: string }) => void }>()
const emit = defineEmits<{ 'update:modelValue': [value: string] }>()
const transport = radioTransport.useBackend()
const words = useRadioWords()
const id = useId()
const text = computed({ get: () => props.modelValue, set: value => emit('update:modelValue', value) })
const { sending, error, tooLong, disabled, send, keydown } = usePost(transport, () => props.room, () => words.person, text, event => props.onSent(event))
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
