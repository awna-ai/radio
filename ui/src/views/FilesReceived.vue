<script setup lang="ts">
import { IconFileText } from '@tabler/icons-vue'
import { formatSize, type Delivery } from '../computers'
import { formatWhen } from '../when'
defineProps<{ files: (Delivery & { app: string })[]; error: string | null; now: number }>()
</script>

<template>
  <div class="card mt-3">
    <div class="card-header"><h3 class="card-title">Files received</h3></div>
    <div v-if="error" class="alert alert-danger m-3" role="alert">{{ error }}</div>
    <div v-if="files.length" class="list-group list-group-flush">
      <div v-for="file in files" :key="`${file.app}:${file.id}`" class="list-group-item"><div class="row align-items-center">
        <div class="col-auto"><IconFileText class="icon" /></div>
        <div class="col"><div>{{ file.name }}</div><div class="text-secondary small">From {{ file.computer }} · {{ file.app }} · {{ formatSize(file.size) }}</div></div>
        <div class="col-auto text-secondary small">{{ formatWhen(file.at, now) }}</div>
      </div></div>
    </div>
    <div v-else class="card-body text-secondary">No files yet.</div>
  </div>
</template>
