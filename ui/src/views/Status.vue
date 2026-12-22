<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { TStatus } from 'tabler-vue'
import { IconRefresh } from '@tabler/icons-vue'
import { radioTransport, readAbout, type About, type RadioError } from '../transport'
import { useRadioWords } from '../words'
import { formatWhen } from '../when'
import Log from './Log.vue'
const props = defineProps<{ onRestartRadio?: () => unknown; onOpenLog?: () => unknown }>()
const emit = defineEmits<{ restarted: [] }>()
const transport = radioTransport.useBackend()
const words = useRadioWords()
const about = ref<About | null>(null)
const error = ref<RadioError | null>(null)
const restarting = ref(false)
const restartFailed = ref(false)
const now = ref(Date.now() / 1000)
let stopped = false
let sequence = 0
let timer: ReturnType<typeof setTimeout> | undefined
const status = computed(() => {
  if (error.value?.kind === 'unreachable') return { color: 'red' as const, text: 'Not running' }
  if (!about.value && !error.value) return null
  if (about.value?.state === 'running') return { color: 'green' as const, text: 'Running' }
  if (about.value?.state === 'stopping') return { color: 'yellow' as const, text: 'Stopping' }
  return { color: 'secondary' as const, text: 'Unknown' }
})
const since = computed(() => {
  if (!about.value) return '—'
  const seconds = about.value.startedAt
  const today = new Date(seconds * 1000).toDateString() === new Date(now.value * 1000).toDateString()
  return `${today ? 'Today ' : ''}${formatWhen(seconds, now.value)}`
})
async function read(): Promise<void> {
  const current = ++sequence
  try { const answer = await readAbout(transport); if (!stopped && current === sequence) { about.value = answer; error.value = null } }
  catch (reason) { if (!stopped && current === sequence) { about.value = null; error.value = reason as RadioError } }
  if (!stopped && current === sequence) now.value = Date.now() / 1000
}
async function restart(): Promise<void> {
  if (restarting.value || !props.onRestartRadio) return
  restarting.value = true; restartFailed.value = false
  try {
    await props.onRestartRadio()
    if (stopped) return
    await new Promise<void>(resolve => { timer = setTimeout(resolve, 1000) })
    if (stopped) return
    await read()
    if (!stopped) emit('restarted')
  } catch { if (!stopped) restartFailed.value = true }
  finally { if (!stopped) restarting.value = false }
}
onMounted(read)
onUnmounted(() => { stopped = true; clearTimeout(timer) })
</script>

<template>
  <div class="row row-cards">
    <div class="col-12 col-lg-4"><div class="card">
      <div class="card-header"><h3 class="card-title">Status</h3></div>
      <div class="card-body"><div class="datagrid">
        <div class="datagrid-item"><div class="datagrid-title">State</div><div><TStatus v-if="status" :color="status.color" dot :animated="about?.state === 'running'">{{ status.text }}</TStatus><template v-else>—</template></div></div>
        <div class="datagrid-item"><div class="datagrid-title">Since</div><div>{{ since }}</div></div>
        <div class="datagrid-item"><div class="datagrid-title">Version</div><div>{{ about?.version ?? '—' }}</div></div>
        <div class="datagrid-item"><div class="datagrid-title">Installed by</div><div>{{ about ? about.installedBy ?? 'Unknown' : '—' }}</div></div>
      </div></div>
      <div class="card-body border-top"><div class="subheader mb-2">Apps using Radio</div>
        <div v-for="app in about?.apps ?? []" :key="app.app" class="d-flex justify-content-between mb-1"><span>{{ app.app }}</span><span v-if="app.members !== null" class="text-secondary">{{ app.members }} {{ app.members === 1 ? 'assistant' : 'assistants' }}</span><span v-else-if="app.appVersion !== null" class="text-secondary">{{ app.appVersion }}</span></div>
        <div v-if="!about" class="text-secondary">—</div>
        <div v-else-if="!about.apps.length" class="text-secondary">No app uses Radio yet.</div>
      </div>
      <div v-if="onRestartRadio || words.offSwitch" class="card-footer">
        <div v-if="onRestartRadio" class="btn-list"><button type="button" class="btn" :disabled="restarting" @click="restart"><IconRefresh class="icon me-1" />{{ restarting ? 'Restarting…' : 'Restart' }}</button></div>
        <div v-if="restartFailed" class="alert alert-danger mt-2" role="alert">Radio could not be restarted.</div>
        <div v-if="words.offSwitch" class="form-hint mt-2">To turn Radio off, use {{ words.offSwitch }}. Turning it off pauses every room until it starts again.</div>
      </div>
    </div></div>
    <div class="col-12 col-lg-8"><Log :on-open-log="onOpenLog" /></div>
  </div>
</template>
