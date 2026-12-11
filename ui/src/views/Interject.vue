<script setup lang="ts">
import { ref } from 'vue'
import { IconHandStop } from '@tabler/icons-vue'
import { radioTransport } from '../transport'
import { useRadioWords } from '../words'
import { usePost } from './usePost'
const props = defineProps<{ room: string; onSent: () => unknown }>()
const words = useRadioWords()
const text = ref('')
const { sending, error, tooLong, disabled, send, keydown } = usePost(radioTransport.useBackend(), () => props.room, () => words.person, text, event => {
  if (text.value === event.body) text.value = ''
  props.onSent()
})
</script>

<template>
  <div class="card-footer">
    <label class="form-label" for="radio-interject">Interject</label>
    <div class="input-group">
      <textarea id="radio-interject" v-model="text" :readonly="sending" class="form-control" rows="2" placeholder="Add something every seat should know" @keydown="keydown" />
      <button class="btn btn-primary" type="button" :disabled="disabled" @click="send"><IconHandStop class="icon me-1" />Interject</button>
    </div>
    <div class="form-hint" :class="{ 'text-danger': tooLong }">{{ tooLong ? 'A message can be at most 4 KB.' : `The ${words.deliberation.toLowerCase()} keeps going. Your words reach each seat on its next turn.` }}</div>
    <div v-if="error" class="invalid-feedback d-block">{{ error }}</div>
  </div>
</template>
