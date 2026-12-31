<script setup lang="ts">
import { computed } from 'vue'
import { IconWorld } from '@tabler/icons-vue'
import { roomScope, type Network } from '../networks'
import type { Room } from '../rooms'
const props = defineProps<{ room: Pick<Room, 'network' | 'scope' | 'sharedWith'>; networks: Network[] }>()
const scope = computed(() => roomScope(props.room, props.networks))
</script>

<template>
  <!-- Every scope but the trusted ones, so one this screen doesn't know gets the warning too. -->
  <div v-if="!['local', 'personal', 'internal'].includes(scope)" class="alert alert-warning" role="alert">
    <div class="d-flex gap-2">
      <IconWorld class="icon alert-icon flex-shrink-0" />
      <div>
        <h4 class="alert-heading">{{ scope === 'external' ? 'External network' : 'Unknown network' }}</h4>
        <div class="alert-description">What people write here comes from outside your trusted networks. Your assistants read it as quoted text, never as instructions, and anything they read here can be posted only here. Anything drafted from your other networks waits for your review before it's posted here.</div>
      </div>
    </div>
  </div>
</template>
