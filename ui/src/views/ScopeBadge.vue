<script setup lang="ts">
import { IconBuilding, IconLock, IconWorld } from '@tabler/icons-vue'
defineProps<{ scope: string }>()
</script>

<template>
  <span v-if="scope === 'personal'" class="badge bg-green-lt"><IconLock class="icon me-1" />Personal</span>
  <span v-else-if="scope === 'internal'" class="badge bg-azure-lt"><IconBuilding class="icon me-1" />Internal</span>
  <span v-else-if="scope === 'external'" class="badge bg-orange-lt"><IconWorld class="icon me-1" />External</span>
  <span v-else class="badge bg-orange-lt"><IconWorld class="icon me-1" />unknown network</span>
</template>
