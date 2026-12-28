<script setup lang="ts">
import { IconBuilding, IconEyeOff, IconRobot, IconWorld } from '@tabler/icons-vue'
import type { Quote } from '../quotes'
defineProps<{ quote: Quote }>()
</script>

<template>
  <div class="d-flex flex-wrap gap-1 mt-1">
    <span v-if="quote.scope === 'internal'" class="badge bg-azure-lt"><IconBuilding class="icon me-1" />Internal</span>
    <span v-else-if="quote.scope === 'external'" class="badge bg-orange-lt"><IconWorld class="icon me-1" />External</span>
    <span v-else class="badge bg-orange-lt"><IconWorld class="icon me-1" />unknown network</span>
    <span v-if="quote.assistantsMayRead" class="badge bg-azure-lt"><IconRobot class="icon me-1" />assistants may read</span>
    <span v-else class="badge bg-secondary-lt"><IconEyeOff class="icon me-1" />people only</span>
  </div>
</template>
