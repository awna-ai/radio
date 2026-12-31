<script setup lang="ts">
import { computed, ref } from 'vue'
import { IconShieldCheck, IconShieldSearch, IconShieldX } from '@tabler/icons-vue'
import { heldKind, heldTitle, type HeldWrite } from '../held'
import type { Network } from '../networks'
import { authorLabel } from '../people'
import { formatWhen } from '../when'
import { useRadioWords } from '../words'
import Place from './Place.vue'
const props = defineProps<{ held: HeldWrite[]; rooms: { key: string; title: string }[]; networks: Network[]; selected: string | null; now: number }>()
const emit = defineEmits<{ select: [id: string] }>()
const words = useRadioWords()
/** How many show before the person asks for the rest, beside the one under review: Radio keeps up to 100 for each network, and the rooms stand under this. */
const few = 5
const all = ref(false)
const shown = computed(() => all.value ? props.held : props.held.filter((item, index) => index < few || item.id === props.selected))
function place(item: HeldWrite) { return { network: item.network, scope: props.networks.find(network => network.id === item.network)?.scope ?? 'unknown', sharedWith: item.sharedWith } }
</script>

<template>
  <div class="card mb-3" data-held>
    <div class="card-header"><h3 class="card-title">Waiting for your review <span class="badge bg-yellow text-yellow-fg ms-1">{{ held.length }}</span></h3></div>
    <div class="list-group list-group-flush">
      <button v-for="item in shown" :key="item.id" type="button" class="list-group-item list-group-item-action" :class="{ active: item.id === selected }" :aria-current="item.id === selected ? 'true' : undefined" @click="emit('select', item.id)">
        <div class="d-flex justify-content-between gap-2">
          <bdi class="fw-bold text-truncate">{{ heldTitle(item, rooms) }}</bdi>
          <span class="text-secondary small">{{ formatWhen(item.heldAt, now) }}</span>
        </div>
        <div class="text-secondary small text-truncate">{{ heldKind(item, words.deliberation) }} · drafted by <bdi>{{ authorLabel(item.author, words.person) }}</bdi></div>
        <div class="mt-1 small text-break"><Place :room="place(item)" :networks="networks" /></div>
        <div class="mt-1">
          <span v-if="item.leakCheck === 'passed'" class="badge bg-green-lt"><IconShieldCheck class="icon me-1" />leak check passed</span>
          <span v-else-if="item.leakCheck === 'flagged'" class="badge bg-red-lt"><IconShieldX class="icon me-1" />leak check found something</span>
          <span v-else class="badge bg-yellow-lt"><IconShieldSearch class="icon me-1" />no leak check</span>
        </div>
      </button>
    </div>
    <div v-if="held.length > shown.length" class="card-footer"><button type="button" class="btn btn-sm" @click="all = true">Show all {{ held.length }}</button></div>
  </div>
</template>
