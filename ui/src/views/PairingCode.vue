<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'
import { IconCopy } from '@tabler/icons-vue'
import { callRadio, radioTransport, RadioError, unreadableMessage } from '../transport'
const emit = defineEmits<{ close: []; busy: [value: boolean] }>()
const transport = radioTransport.useBackend()
const state = ref<'making' | 'shown' | 'expired' | 'failed'>('making')
const code = ref<{ text: string; id: string; expiresAt: number } | null>(null)
const error = ref<string | null>(null)
const copyingFailed = ref(false)
const cancelling = ref(false)
const now = ref(Date.now() / 1000)
let timer: ReturnType<typeof setTimeout> | undefined
let stopped = false
function tick(): void {
  clearTimeout(timer)
  now.value = Date.now() / 1000
  if (code.value && now.value >= code.value.expiresAt) { code.value = null; state.value = 'expired'; emit('busy', false) }
  if (!stopped && code.value) timer = setTimeout(tick, 1000)
}
function revoke(id: string): void { void callRadio(transport, 'code_revoke', { id }).catch(() => {}) }
async function make(): Promise<void> {
  clearTimeout(timer)
  code.value = null
  state.value = 'making'; error.value = null; copyingFailed.value = false; emit('busy', true)
  try {
    const answer = await callRadio(transport, 'code_create', { ttl: 900 })
    if (typeof answer.code !== 'string' || typeof answer.code_id !== 'string' || typeof answer.expires_at !== 'number' || !Number.isFinite(answer.expires_at)) {
      if (typeof answer.code_id === 'string') revoke(answer.code_id)
      throw new RadioError('code_create', 'unreadable', unreadableMessage)
    }
    if (stopped) { revoke(answer.code_id); return }
    code.value = { text: answer.code, id: answer.code_id, expiresAt: answer.expires_at }; state.value = 'shown'; tick()
  } catch (reason) {
    if (!stopped) { error.value = (reason as RadioError).message; state.value = 'failed'; emit('busy', false) }
  }
}
async function copy(): Promise<void> {
  if (!code.value) return
  const current = code.value
  try {
    if (!navigator.clipboard) throw new Error('clipboard missing')
    await navigator.clipboard.writeText(current.text)
  } catch { if (code.value === current) copyingFailed.value = true }
}
async function cancel(): Promise<void> {
  if (!code.value || cancelling.value) return
  const current = code.value
  cancelling.value = true; error.value = null
  try {
    await callRadio(transport, 'code_revoke', { id: current.id })
    if (code.value !== current) return
    clearTimeout(timer)
    code.value = null
    if (!stopped) emit('close')
  } catch (reason) { if (!stopped && code.value === current) error.value = (reason as RadioError).message }
  finally { cancelling.value = false }
}
onMounted(make)
onUnmounted(() => { stopped = true; clearTimeout(timer); if (code.value) revoke(code.value.id); code.value = null })
</script>

<template>
  <div class="card">
    <div class="card-header"><h3 class="card-title">Add a computer</h3></div>
    <div class="card-body">
      <p v-if="state === 'making'" class="text-secondary mb-0">Making a code…</p>
      <template v-else-if="state === 'shown' && code">
        <p class="text-secondary">On the other computer, open Radio and choose <strong>Join</strong>, then type this code.</p>
        <div class="h3 font-monospace text-center text-break user-select-all my-3">{{ code.text }}</div>
        <div class="text-secondary small text-center mb-3">Works once. Expires in {{ Math.ceil((code.expiresAt - now) / 60) }} {{ Math.ceil((code.expiresAt - now) / 60) === 1 ? 'minute' : 'minutes' }}.</div>
        <button type="button" class="btn w-100 mb-2" @click="copy"><IconCopy class="icon me-1" />{{ copyingFailed ? 'Select the code and copy it' : 'Copy the code' }}</button>
        <div v-if="error" class="alert alert-danger" role="alert">{{ error }}</div>
        <button type="button" class="btn w-100" :disabled="cancelling" @click="cancel">Cancel this code</button>
      </template>
      <template v-else-if="state === 'expired'">
        <p class="text-secondary">This code has expired.</p>
        <button type="button" class="btn btn-primary w-100" @click="make">Make a new code</button>
        <button type="button" class="btn w-100 mt-2" @click="emit('close')">Close</button>
      </template>
      <template v-else>
        <div class="alert alert-danger" role="alert">{{ error }}</div>
        <button type="button" class="btn w-100 mt-2" @click="emit('close')">Close</button>
      </template>
    </div>
  </div>
</template>
