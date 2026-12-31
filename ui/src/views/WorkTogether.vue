<script setup lang="ts">
import { computed } from 'vue'
import type { Network } from '../networks'
import type { Marks } from './useMarks'
import MarkNote from './MarkNote.vue'
const props = defineProps<{ network: Network; label: string; marks: Marks; /** Whether this computer is a shared one. */ sharedComputer: boolean }>()
const state = computed(() => props.marks.of(props.network.id, 'together'))
const mine = computed(() => props.network.scope === 'internal' && !props.sharedComputer)
function turn(on: boolean): void { void props.marks.ask(props.network, props.label, { kind: 'together', on }) }
</script>

<template>
  <div class="card">
    <div class="card-header"><h3 class="card-title">Work together</h3></div>
    <div class="card-body text-secondary small">
      <template v-if="network.worksTogether">On. Everyone in <bdi>{{ label }}</bdi> turned it on, so it works like your own computers: apps may send files and messages to each other and run work on each other's computers.</template>
      <template v-else-if="network.scope === 'internal'">Off. It turns on only when everyone in <bdi>{{ label }}</bdi> turns it on. Then apps may send files and messages to each other and run work on each other's computers.<template v-if="mine">{{ ' ' }}Radio says here only when everyone's is on, not whether this computer's is.</template></template>
      <template v-else>Off. An external network never works together.</template>
      <template v-if="mine">
        <div class="btn-list mt-2">
          <button v-if="!network.worksTogether" type="button" class="btn btn-sm" :disabled="state.busy" @click="turn(true)">Turn on here</button>
          <button type="button" class="btn btn-sm" :disabled="state.busy" @click="turn(false)">Turn off here</button>
        </div>
        <MarkNote :state="state" :on-close="() => marks.close(network.id, 'together')">This computer's stays as it is until you choose Change there.</MarkNote>
      </template>
    </div>
  </div>
</template>
