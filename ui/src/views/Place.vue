<script setup lang="ts">
import { computed } from 'vue'
import { local, networkLabel, roomScope, shared, type Network } from '../networks'
import type { Room } from '../rooms'
import { useRadioWords } from '../words'
import ScopeBadge from './ScopeBadge.vue'
const props = defineProps<{ room: Pick<Room, 'network' | 'scope' | 'sharedWith'>; networks: Network[] }>()
const words = useRadioWords()
const network = computed(() => props.networks.find(item => item.id === props.room.network))
</script>

<template>
  <template v-if="room.network === local">on {{ words.thisComputer }}</template>
  <template v-else>
    <ScopeBadge :scope="roomScope(room, networks)" />{{ ' ' }}<bdi>{{ networkLabel(room.network, networks) }}</bdi>
    <template v-if="room.sharedWith !== undefined"> · with <bdi>{{ networkLabel(room.sharedWith, networks) }}</bdi></template>
    <template v-if="network?.state === 'member' && shared(network.scope)"> · {{ network.direct ? 'direct allowed' : 'relay only' }}</template>
  </template>
</template>
