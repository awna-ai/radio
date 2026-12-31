<script setup lang="ts">
import { computed } from 'vue'
import type { Network } from '../networks'
import { freePort } from '../standing'
import type { Marks } from './useMarks'
import MarkNote from './MarkNote.vue'
const props = defineProps<{ network: Network; label: string; networks: Network[]; marks: Marks; /** Whether this computer is a shared one. */ sharedComputer: boolean }>()
const state = computed(() => props.marks.of(props.network.id, 'direct'))
function change(): void { void props.marks.ask(props.network, props.label, { kind: 'direct', port: props.network.direct ? null : freePort(props.networks, props.marks.portsBut(props.network.id)) }) }
</script>

<template>
  <div class="form-label">Connection</div>
  <div>{{ network.direct ? `Direct allowed, on port ${network.port}` : 'Relay only' }}</div>
  <div v-if="network.direct" class="form-hint">Computers in <bdi>{{ label }}</bdi> may connect to this one directly. That is faster, but the others learn this computer's address, and so does the network's relay.</div>
  <div v-else class="form-hint">Everything goes through the network's relay. It sees this computer's address, and which computers talk, when and how much, never what they say. The other computers don't learn that address, unless one of them runs the relay.<template v-if="network.scope === 'external'">{{ ' ' }}An external network is never direct.</template><template v-else-if="!sharedComputer">{{ ' ' }}A direct connection is faster, but the others learn this computer's address.</template></div>
  <template v-if="network.scope === 'internal' && !sharedComputer">
    <button type="button" class="btn btn-sm mt-2" :disabled="state.busy" @click="change">{{ network.direct ? 'Use the relay only' : 'Allow direct connections' }}</button>
    <MarkNote :state="state" :on-close="() => marks.close(network.id, 'direct')">It stays {{ network.direct ? 'direct' : 'relay only' }} until you choose Change there.</MarkNote>
  </template>
</template>
