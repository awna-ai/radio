<script setup lang="ts">
import { ref } from 'vue'
import { IconCopy } from '@tabler/icons-vue'
import type { KeyFile } from '../starting'
const props = defineProps<{ file: KeyFile }>()
const emit = defineEmits<{ saved: [] }>()
const safe = ref(false)
const copyingFailed = ref(false)
async function copy(): Promise<void> {
  copyingFailed.value = false
  try {
    if (!navigator.clipboard) throw new Error('clipboard missing')
    await navigator.clipboard.writeText(props.file.path)
  } catch { copyingFailed.value = true }
}
</script>

<template>
  <div class="card mb-3" data-recovery-key>
    <div class="card-status-start bg-yellow"></div>
    <div class="card-header"><div><h3 class="card-title">{{ file.name }} is started</h3><div class="text-secondary small">One thing left: save its recovery key.</div></div></div>
    <div class="card-body">
      <p>Radio wrote the network's recovery key to a file, once. If this computer is lost, that key is what will let another computer take over the network. Radio can't do that yet. Anybody who has the key could do the same, so don't leave the file here.</p>
      <div class="d-flex gap-3 mb-3"><span class="avatar avatar-sm bg-blue-lt flex-shrink-0">1</span><div class="flex-fill">
        <div class="fw-bold mb-1">Open this file</div>
        <div class="input-group">
          <input type="text" class="form-control font-monospace" :value="file.path" readonly aria-label="Where the recovery key file is" />
          <button type="button" class="btn" @click="copy"><IconCopy class="icon me-1" />{{ copyingFailed ? 'Select the path and copy it' : 'Copy the path' }}</button>
        </div>
      </div></div>
      <div class="d-flex gap-3 mb-3"><span class="avatar avatar-sm bg-blue-lt flex-shrink-0">2</span><div class="flex-fill">
        <div class="fw-bold">Save the key in your password manager</div>
        <div class="text-secondary small">Name the entry after the network. This screen never shows the key.</div>
      </div></div>
      <div class="d-flex gap-3 mb-3"><span class="avatar avatar-sm bg-blue-lt flex-shrink-0">3</span><div class="flex-fill">
        <div class="fw-bold">Delete the file, and empty the Trash</div>
        <div class="text-secondary small">Time Machine leaves this file out. If you use another backup, check that it does too.</div>
      </div></div>
      <label class="form-check mb-0">
        <input v-model="safe" type="checkbox" class="form-check-input" />
        <span class="form-check-label">The key is in my password manager, and the file is deleted</span>
        <span class="form-check-description">Radio can't check this. Until you say so, this stays at the top of the network's page.</span>
      </label>
    </div>
    <div class="card-footer"><button type="button" class="btn btn-primary" :disabled="!safe" @click="emit('saved')">Done</button></div>
  </div>
</template>
