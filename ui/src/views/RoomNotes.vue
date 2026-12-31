<script setup lang="ts">
import { computed } from 'vue'
import { networkLabel, type Network } from '../networks'
const props = defineProps<{ note: string | null; network: string; networks: Network[] }>()
const full = computed(() => props.networks.find(item => item.id === props.network)?.full ?? false)
</script>

<template>
  <div v-if="note !== null" class="alert alert-warning text-break" role="alert">{{ note }}</div>
  <div v-if="full" class="alert alert-warning" role="alert">The rooms of <bdi>{{ networkLabel(network, networks) }}</bdi> take all the space they may on this computer, so new messages don’t arrive and nothing can be written there.</div>
</template>
