<script setup lang="ts">
import { nextTick, ref } from 'vue'
import { keyboardFree } from './keyboard'
/** A button that says what it does, in the slot, and does it only on a second click. For what Radio itself asks nobody about. */
const props = withDefaults(defineProps<{ label: string; /** The second click. */ yes: string; no?: string; primary?: boolean; /** Does it, and answers why it couldn't. */ act: () => Promise<string | null> }>(), { no: 'Not now', primary: false })
const asking = ref(false)
const busy = ref(false)
const error = ref<string | null>(null)
const root = ref<HTMLElement>()
const opener = ref<HTMLButtonElement>()
const back = ref<HTMLButtonElement>()
async function ask(on: boolean): Promise<void> {
  const free = keyboardFree(root.value)
  asking.value = on
  error.value = null
  await nextTick()
  if (free) (on ? back : opener).value?.focus({ preventScroll: true })
}
async function go(): Promise<void> {
  if (busy.value) return
  busy.value = true
  const failure = await props.act()
  busy.value = false
  if (failure === null) void ask(false)
  else error.value = failure
}
</script>

<template>
  <span ref="root" :class="asking ? 'd-block w-100' : 'd-inline-block'">
    <button v-if="!asking" ref="opener" type="button" class="btn btn-sm" :class="{ 'btn-primary': primary }" @click="ask(true)">{{ label }}</button>
    <span v-else class="d-block border rounded p-3 mt-1">
      <span class="d-block text-secondary small mb-2"><slot /></span>
      <span class="btn-list">
        <button type="button" class="btn btn-sm btn-primary text-wrap text-break" :disabled="busy" @click="go">{{ yes }}</button>
        <button ref="back" type="button" class="btn btn-sm" :disabled="busy" @click="ask(false)">{{ no }}</button>
      </span>
      <span v-if="error" class="invalid-feedback d-block text-break" role="alert">{{ error }}</span>
    </span>
  </span>
</template>
