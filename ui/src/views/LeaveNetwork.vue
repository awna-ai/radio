<script setup lang="ts">
import { computed } from 'vue'
import { IconLogout, IconTrash } from '@tabler/icons-vue'
import type { Network } from '../networks'
import type { Marks } from './useMarks'
import MarkNote from './MarkNote.vue'
/** Leaving a network, then deleting what stays of it. Radio's own alert says what goes for good, so this doesn't ask twice. */
const props = defineProps<{ network: Network; label: string; marks: Marks; /** Whether this computer is a shared one. */ sharedComputer: boolean }>()
const kind = computed(() => props.network.state === 'left' ? 'deleting' : 'leaving')
const state = computed(() => props.marks.of(props.network.id, kind.value))
</script>

<template>
  <div class="card mt-3">
    <div class="card-body">
      <div class="d-flex flex-wrap gap-2 align-items-center justify-content-between">
        <div v-if="kind === 'deleting'" class="text-secondary small">What <bdi>{{ label }}</bdi> left here stays until you delete it. To join it again, delete it first.</div>
        <div v-else class="text-secondary small">Leaving keeps the rooms of <bdi>{{ label }}</bdi> on this computer, read only, until you delete them.</div>
        <button v-if="!sharedComputer" type="button" class="btn btn-outline-danger btn-sm" :disabled="state.busy" @click="marks.ask(network, label, { kind })"><component :is="kind === 'deleting' ? IconTrash : IconLogout" class="icon me-1" /><span v-if="kind === 'deleting'">Delete <bdi>{{ label }}</bdi> here</span><span v-else>Leave <bdi>{{ label }}</bdi></span></button>
      </div>
      <div v-if="sharedComputer" class="form-hint">This is a shared computer, so it {{ kind === 'deleting' ? 'deletes that' : 'leaves a network' }} only at its own command line.</div>
      <MarkNote :state="state" :on-close="() => marks.close(network.id, kind)">{{ kind === 'deleting' ? 'Nothing is deleted until you choose Delete there.' : 'This computer stays in the network until you choose Leave there.' }}</MarkNote>
    </div>
  </div>
</template>
