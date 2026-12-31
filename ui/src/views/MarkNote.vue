<script setup lang="ts">
import type { MarkState } from './useMarks'
import AskedNote from './AskedNote.vue'
/** What stands under a mark once the person asked to change it. */
defineProps<{ state: Readonly<MarkState>; onClose: () => void }>()
</script>

<template>
  <AskedNote v-if="state.asked" :on-close="onClose" :unseen="!state.tells"><slot /></AskedNote>
  <div v-if="state.error" class="invalid-feedback d-block text-break" role="alert">{{ state.error }}</div>
</template>
