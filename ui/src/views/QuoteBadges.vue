<script setup lang="ts">
import { IconEyeOff, IconRobot } from '@tabler/icons-vue'
import type { Quote } from '../quotes'
import ScopeBadge from './ScopeBadge.vue'
defineProps<{ quote: Quote }>()
</script>

<template>
  <div class="d-flex flex-wrap gap-1 mt-1">
    <!-- Radio quotes only what came from these two. -->
    <ScopeBadge :scope="['internal', 'external'].includes(quote.scope) ? quote.scope : 'unknown'" />
    <span v-if="quote.assistantsMayRead" class="badge bg-azure-lt"><IconRobot class="icon me-1" />assistants may read</span>
    <span v-else class="badge bg-secondary-lt"><IconEyeOff class="icon me-1" />people only</span>
  </div>
</template>
