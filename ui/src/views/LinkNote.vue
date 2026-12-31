<script setup lang="ts">
import type { StepState } from './useLinking'
import AskedNote from './AskedNote.vue'
/** What stands under a step on a network's links once the person took it. */
defineProps<{ state?: Readonly<StepState>; onClose: () => void }>()
</script>

<template>
  <AskedNote v-if="state?.asked" :on-close="onClose" :unseen="!state.shows"><slot /></AskedNote>
  <div v-if="state?.error" class="alert alert-danger alert-dismissible mt-2 mb-0 text-break" role="alert">{{ state.error }}<button type="button" class="btn-close" aria-label="Close" @click="onClose()" /></div>
</template>
