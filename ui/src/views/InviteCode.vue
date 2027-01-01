<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, useId } from 'vue'
import { IconAlertTriangle, IconCopy } from '@tabler/icons-vue'
import { cancelCode, lifetimes, makeCode, readCodes, runsOutWords, usesMost, type MadeCode, type OpenCode } from '../asking'
import { readCode } from '../joining'
import { apart } from '../networks'
import { inQuotes } from '../quotes'
import { standingWords } from '../standing'
import { radioTransport, type RadioError } from '../transport'
import { keyboardFree } from './keyboard'
/** Codes that let people ask to join a network. Unlike the code for a computer of the person's own, one goes on working when this closes. */
const props = defineProps<{ network: string; label: string; /** Whether this computer lets others in. If not, the codes that still work can only be cancelled. */ admits: boolean }>()
const emit = defineEmits<{ close: [] }>()
const transport = radioTransport.useBackend()
const usesId = useId()
const lifetimeId = useId()
const uses = ref<number | string>(1)
const ttl = ref(lifetimes[0]!.ttl)
const usable = computed(() => typeof uses.value === 'number' && Number.isInteger(uses.value) && uses.value >= 1 && uses.value <= usesMost)
/** The code just made, only here and only until this closes. */
const made = ref<MadeCode | null>(null)
/** Why the code just made went by itself. */
const ended = ref<string | null>(null)
const copied = ref<'no' | 'yes' | 'failed'>('no')
const open = ref<OpenCode[]>([])
const listError = ref<string | null>(null)
const busy = ref(false)
const error = ref<string | null>(null)
const root = ref<HTMLElement>()
const input = ref<HTMLInputElement>()
const now = ref(Date.now() / 1000)
/** Those besides the one just made. */
const others = computed(() => open.value.filter(code => code.id !== made.value?.id && code.expiresAt > now.value))
/** How many can still ask with the made one. */
const left = computed(() => open.value.find(code => code.id === made.value?.id)?.uses ?? uses.value as number)
const relays = computed(() => made.value === null ? [] : readCode(made.value.text)?.relays ?? null)
let timer: ReturnType<typeof setTimeout> | undefined
let stopped = false
let reads = 0
function why(reason: unknown): string { return standingWords(reason, apart(props.label)) }
async function read(): Promise<void> {
  clearTimeout(timer)
  // Each new read, so one after a code is made too, takes the place of the last.
  const own = ++reads
  now.value = Date.now() / 1000
  if (made.value !== null && now.value >= made.value.expiresAt) await end('That code ran out.')
  try {
    const codes = await readCodes(transport, props.network)
    if (stopped || own !== reads) return
    open.value = codes; listError.value = null
    // It was about a code that is gone.
    if (!props.admits && !others.value.length) error.value = null
    if (made.value !== null && !codes.some(code => code.id === made.value!.id)) await end('Nobody else can ask with that code: it was used or cancelled.')
  } catch (reason) { if (!stopped && own === reads) listError.value = (reason as RadioError).message }
  if (stopped || own !== reads) return
  const runsOut = made.value === null ? Infinity : made.value.expiresAt * 1000 - Date.now()
  timer = setTimeout(read, Math.max(0, Math.min(10_000, runsOut)))
}
/** Takes away the code on screen, which the person didn't ask for. */
async function end(why: string): Promise<void> {
  const free = keyboardFree(root.value)
  made.value = null; ended.value = why
  await nextTick()
  if (free) input.value?.focus({ preventScroll: true })
}
async function make(): Promise<void> {
  if (busy.value || !usable.value) return
  busy.value = true; error.value = null; ended.value = null; copied.value = 'no'
  try {
    const code = await makeCode(transport, props.network, ttl.value, uses.value as number)
    // Nobody saw it, and it would work all the same.
    if (stopped) { void cancelCode(transport, props.network, code.id).catch(() => {}); return }
    made.value = code
  } catch (reason) { if (!stopped) error.value = why(reason) }
  busy.value = false
  if (!stopped) await read()
}
async function copy(): Promise<void> {
  try {
    await navigator.clipboard.writeText(made.value!.text)
    copied.value = 'yes'
  } catch { copied.value = 'failed' }
}
async function cancel(id: string): Promise<void> {
  if (busy.value) return
  busy.value = true; error.value = null
  try {
    await cancelCode(transport, props.network, id)
    if (made.value?.id === id) made.value = null
  } catch (reason) { error.value = why(reason) }
  busy.value = false
  if (!stopped) await read()
}
onMounted(async () => { void read(); await nextTick(); input.value?.focus({ preventScroll: true }) })
onUnmounted(() => { stopped = true; clearTimeout(timer); made.value = null })
</script>

<template>
  <div v-if="admits || others.length || listError || error" ref="root" class="card-body border-bottom">
    <template v-if="made">
      <div class="form-label">Your invite code</div>
      <div class="invite-code font-monospace small text-break user-select-all border rounded p-2 mb-2">{{ made.text }}</div>
      <div v-if="relays?.length === 0" class="alert alert-warning" role="alert"><div class="d-flex gap-2"><IconAlertTriangle class="icon alert-icon flex-shrink-0" /><div><bdi>{{ label }}</bdi> has no relay yet, so nobody can join with this code. Cancel it, put the network on a relay, and make a new one.</div></div></div>
      <p class="text-secondary small mb-2">Radio shows this code only now. Send it like a password, only to {{ uses === 1 ? 'the person' : 'the people' }} you mean to invite. Whoever has it can ask to join, and nobody is in until you let them in here, on this computer. It also tells them the key this computer has in <bdi>{{ label }}</bdi><template v-if="relays?.length"> and the network's relay, <bdi class="text-break">{{ relays.join(', ') }}</bdi></template>.</p>
      <p class="text-secondary small">{{ left === 1 ? '1 person' : `${left.toLocaleString('en')} people` }} can still ask with it. {{ runsOutWords(made.expiresAt - now) }} It goes on working after you close this.</p>
      <div class="btn-list">
        <button type="button" class="btn btn-primary" @click="copy"><IconCopy class="icon me-1" />{{ copied === 'yes' ? 'Copied' : 'Copy the code' }}</button>
        <button type="button" class="btn" @click="emit('close')">Done</button>
        <button type="button" class="btn" :disabled="busy" @click="cancel(made.id)">Cancel this code</button>
      </div>
      <div v-if="copied === 'failed'" class="form-hint text-danger" role="alert">It couldn't be copied. Select the code and copy it yourself.</div>
    </template>
    <form v-else-if="admits" class="invite-form" @submit.prevent="make">
      <div v-if="ended" class="text-secondary mb-2" role="status">{{ ended }}</div>
      <div class="row g-3">
        <div class="col-sm-6">
          <label class="form-label" :for="usesId">How many people can ask with it</label>
          <input :id="usesId" ref="input" v-model.number="uses" type="number" min="1" :max="usesMost" step="1" class="form-control" :readonly="busy">
          <div v-if="!usable" class="form-hint text-danger">From 1 to 1,000.</div>
        </div>
        <div class="col-sm-6">
          <label class="form-label" :for="lifetimeId">How long it works</label>
          <select :id="lifetimeId" v-model.number="ttl" class="form-select" :disabled="busy"><option v-for="lifetime in lifetimes" :key="lifetime.ttl" :value="lifetime.ttl">{{ lifetime.words }}</option></select>
        </div>
      </div>
      <div class="form-hint mt-2">A code only lets somebody ask to join <bdi>{{ label }}</bdi>. {{ uses === 1 ? 'They still wait' : 'Each of them still waits' }} until you let them in.</div>
      <div class="btn-list mt-3">
        <button type="submit" class="btn btn-primary" :disabled="busy || !usable">Make a code</button>
        <button type="button" class="btn" @click="emit('close')">Close</button>
      </div>
    </form>
    <div v-if="error" class="invalid-feedback d-block text-break" role="alert">{{ error }}</div>
    <div v-if="listError" class="text-danger small mt-3" role="alert">The codes that still work can't be shown: {{ listError }}</div>
    <div v-if="others.length" :class="{ 'mt-3': admits }">
      <div class="form-label">{{ made ? 'Other codes that still work' : 'Codes that still work' }}</div>
      <div v-if="!admits" class="text-secondary small">They were made on this computer. Whoever asks with one asks here, and this computer can't let them in. Cancel them, and have somebody who lets people in make new ones.</div>
      <div v-for="code in others" :key="code.id" class="d-flex flex-wrap gap-2 align-items-center justify-content-between py-1">
        <div class="small text-break"><template v-if="code.name !== undefined"><bdi class="fw-bold">{{ inQuotes(code.name) }}</bdi>{{ ' ' }}</template><span class="text-secondary">{{ code.uses === 1 ? '1 person' : `${code.uses.toLocaleString('en')} people` }} can still ask with it. {{ runsOutWords(code.expiresAt - now) }}</span></div>
        <button type="button" class="btn btn-sm" :disabled="busy" @click="cancel(code.id)">Cancel this code</button>
      </div>
    </div>
  </div>
</template>
