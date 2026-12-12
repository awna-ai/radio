<script setup lang="ts">
import { computed, ref } from 'vue'
import { IconFileText } from '@tabler/icons-vue'
import { radioTransport } from '../transport'
import { formatLogLine, isProblem } from '../log'
import { useLog } from './useLog'
defineProps<{ onOpenLog?: () => unknown }>()
const { lines, loaded, error, now } = useLog(radioTransport.useBackend())
const show = ref('Everything')
const shown = computed(() => lines.value.filter(line => show.value !== 'Problems only' || isProblem(line))
  .slice().reverse().map(line => formatLogLine(line, now.value)))
</script>

<template>
  <div class="card">
    <div class="card-header"><h3 class="card-title">Log</h3><div class="card-actions btn-list">
      <select v-model="show" class="form-select form-select-sm w-auto" aria-label="Show"><option>Everything</option><option>Problems only</option></select>
      <button v-if="onOpenLog" type="button" class="btn btn-sm" @click="onOpenLog()"><IconFileText class="icon me-1" />Open the file</button>
    </div></div>
    <div v-if="!loaded && !error" class="card-body text-secondary">Reading the log…</div>
    <div v-else-if="!loaded && error" class="card-body"><div class="alert mb-0" :class="error.kind === 'unreachable' ? 'alert-warning' : 'alert-danger'" role="alert">{{ error.kind === 'unreachable' ? "Radio isn't running, so its log can't be read here." : error.message }}</div></div>
    <div v-else class="card-body">
      <div v-if="error" class="alert alert-danger" role="alert">{{ error.message }}</div>
      <pre v-if="shown.length" class="mb-0 small">{{ shown.join('\n') }}</pre>
      <div v-else class="text-secondary">{{ lines.length ? `No problems in the last ${lines.length} lines.` : 'The log is empty.' }}</div>
    </div>
  </div>
</template>
