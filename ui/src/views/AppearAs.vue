<script setup lang="ts">
import { computed, nextTick, ref, useId } from 'vue'
import { apart } from '../networks'
import { inQuotes, type Participant } from '../quotes'
import { nameFits, setName, standingWords } from '../standing'
import { radioTransport, type RadioError } from '../transport'
import { keyboardFree } from './keyboard'
const props = defineProps<{ network: string; label: string; own: Participant }>()
const emit = defineEmits<{ /** Null when Radio didn't say whether it changed. */ named: [participant: Participant | null] }>()
const transport = radioTransport.useBackend()
const inputId = useId()
/** What the person types, or null while they aren't changing it. */
const name = ref<string | null>(null)
const busy = ref(false)
const error = ref<string | null>(null)
const disabled = computed(() => busy.value || name.value === null || !nameFits(name.value) || name.value === props.own.name)
const input = ref<HTMLInputElement>()
const opener = ref<HTMLButtonElement>()
async function open(): Promise<void> { name.value = props.own.name ?? ''; error.value = null; await nextTick(); input.value?.focus() }
const form = ref<HTMLFormElement>()
async function shut(): Promise<void> {
  const free = keyboardFree(form.value)
  name.value = null
  await nextTick()
  if (free) opener.value?.focus({ preventScroll: true })
}
async function save(): Promise<void> {
  if (disabled.value) return
  busy.value = true
  error.value = null
  try {
    const participant = await setName(transport, props.network, name.value!)
    emit('named', participant)
    void shut()
  } catch (reason) {
    error.value = standingWords(reason, apart(props.label))
    if ((reason as RadioError).kind !== 'refused') emit('named', null)
  } finally { busy.value = false }
}
</script>

<template>
  <button v-if="name === null" ref="opener" type="button" class="btn btn-sm mt-2" @click="open">{{ own.name === undefined ? 'Give it a name' : 'Change name' }}</button>
  <form v-else ref="form" class="mt-2" @submit.prevent="save">
    <label class="form-label" :for="inputId">This computer's name in <bdi>{{ label }}</bdi></label>
    <div class="d-flex flex-wrap gap-2">
      <input :id="inputId" ref="input" v-model="name" type="text" class="form-control w-auto flex-fill" autocomplete="off" :readonly="busy" @input="error = null">
      <button type="submit" class="btn btn-primary" :disabled="disabled">Save</button>
      <button type="button" class="btn" :disabled="busy" @click="shut">Cancel</button>
    </div>
    <div class="form-hint">Everyone in <bdi>{{ label }}</bdi> sees it, beside what this computer wrote before too. A name can't be taken away again, only changed.<template v-if="own.vouched && own.name !== undefined">{{ ' ' }}Whoever vouched for <bdi>{{ inQuotes(own.name) }}</bdi> hasn't vouched for the new one.</template></div>
    <div v-if="name.trim() && !nameFits(name)" class="form-hint text-danger">That is too long for a name.</div>
    <div v-if="error" class="invalid-feedback d-block text-break" role="alert">{{ error }}</div>
  </form>
</template>
