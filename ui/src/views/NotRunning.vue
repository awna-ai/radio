<script setup lang="ts">
import { IconAlertTriangle, IconPlayerPlay } from '@tabler/icons-vue'
import type { RadioError } from '../transport'
defineProps<{ error: RadioError; what: string; description: string; onStartRadio?: () => unknown; heading?: string }>()
const emit = defineEmits<{ log: [] }>()
</script>

<template>
  <div class="alert" :class="error.kind === 'unreachable' ? 'alert-warning' : 'alert-danger'" role="alert">
    <div class="d-flex gap-2">
      <IconAlertTriangle class="icon alert-icon" />
      <div>
        <h4 class="alert-heading">{{ error.kind === 'unreachable' ? "Radio isn't running" : heading ?? `${what} can't be shown` }}</h4>
        <div class="alert-description">{{ error.kind === 'unreachable' ? description : error.message }}</div>
        <div v-if="error.kind === 'unreachable'" class="btn-list mt-2">
          <button v-if="onStartRadio" type="button" class="btn btn-warning btn-sm" @click="onStartRadio()"><IconPlayerPlay class="icon me-1" />Start Radio</button>
          <button type="button" class="btn btn-sm" @click="emit('log')">See the log</button>
        </div>
      </div>
    </div>
  </div>
</template>
