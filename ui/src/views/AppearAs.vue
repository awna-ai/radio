<script setup lang="ts">
import { computed, nextTick, ref, useId } from 'vue'
import type { Network } from '../networks'
import { inQuotes, type Participant } from '../quotes'
import { cleanName, nameFits } from '../standing'
import type { Marks } from './useMarks'
import { keyboardFree } from './keyboard'
import MarkNote from './MarkNote.vue'
const props = defineProps<{ network: Network; label: string; own: Participant; marks: Marks; /** Whether this computer is a shared one. */ sharedComputer: boolean }>()
const inputId = useId()
/** What the person types, or null while they aren't changing it. */
const name = ref<string | null>(null)
const state = computed(() => props.marks.of(props.network.id, 'name'))
const disabled = computed(() => state.value.busy || name.value === null || !nameFits(name.value) || cleanName(name.value) === props.own.name)
const input = ref<HTMLInputElement>()
function forgive(): void { props.marks.forgive(props.network.id, 'name') }
const opener = ref<HTMLButtonElement>()
const form = ref<HTMLFormElement>()
async function open(): Promise<void> { name.value = props.own.name ?? ''; await nextTick(); input.value?.focus() }
async function shut(): Promise<void> {
  const free = keyboardFree(form.value)
  name.value = null
  await nextTick()
  if (free) opener.value?.focus({ preventScroll: true })
}
async function save(): Promise<void> {
  if (disabled.value) return
  if (await props.marks.ask(props.network, props.label, { kind: 'name', name: name.value! })) void shut()
}
</script>

<template>
  <div v-if="sharedComputer" class="form-hint">This is a shared computer, so its name changes only at its own command line.</div>
  <button v-else-if="name === null" ref="opener" type="button" class="btn btn-sm mt-2" @click="open">{{ own.name === undefined ? 'Give it a name' : 'Change name' }}</button>
  <form v-else ref="form" class="mt-2" @submit.prevent="save">
    <label class="form-label" :for="inputId">This computer's name in <bdi>{{ label }}</bdi></label>
    <div class="d-flex flex-wrap gap-2">
      <input :id="inputId" ref="input" v-model="name" type="text" class="form-control w-auto flex-fill" autocomplete="off" :readonly="state.busy" @input="forgive">
      <button type="submit" class="btn btn-primary" :disabled="disabled">Save</button>
      <button type="button" class="btn" :disabled="state.busy" @click="forgive(); shut()">Cancel</button>
    </div>
    <div class="form-hint">Everyone in <bdi>{{ label }}</bdi> sees it, beside what this computer wrote before too. A name can't be taken away again, only changed.<template v-if="own.vouched && own.name !== undefined">{{ ' ' }}Whoever vouched for <bdi>{{ inQuotes(own.name) }}</bdi> hasn't vouched for the new one.</template></div>
    <div v-if="name.trim() && !nameFits(name)" class="form-hint text-danger">That is too long for a name.</div>
  </form>
  <MarkNote :state="state" :on-close="() => marks.close(network.id, 'name')"><template v-if="own.name === undefined">It has no name there until you choose Change in the alert.</template><template v-else>It stays <bdi>{{ inQuotes(own.name) }}</bdi> until you choose Change there.</template></MarkNote>
</template>
