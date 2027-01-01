<script setup lang="ts">
import { IconQuestionMark } from '@tabler/icons-vue'
import type { LostStart } from '../starting'
defineProps<{ lost: LostStart }>()
const emit = defineEmits<{ close: [] }>()
</script>

<template>
  <div class="alert alert-warning alert-dismissible text-body" role="alert" data-lost-start><div class="d-flex gap-2">
    <IconQuestionMark class="icon alert-icon flex-shrink-0" />
    <div>
      <h4 class="alert-heading text-body">Radio's answer didn't arrive</h4>
      <!-- Only the lost answer said where the key is, so this has to. -->
      <div class="alert-description text-body">The network may have started. <template v-if="lost.scope === 'personal'">Look at <strong>Your computers</strong></template><template v-else>Look for <strong>{{ lost.name }}</strong></template> in the list before you try again. If it did start, its recovery key is in <template v-if="lost.scope === 'personal'"><code>~/.config/radio/recovery.key</code></template><template v-else>a file in <code>~/.config/radio/networks</code></template>: save the key in your password manager and delete the file.</div>
    </div>
  </div><button type="button" class="btn-close" aria-label="Close" @click="emit('close')" /></div>
</template>
